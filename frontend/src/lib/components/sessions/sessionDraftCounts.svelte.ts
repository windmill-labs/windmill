import { SvelteMap } from 'svelte/reactivity'
import {
	getDraftItems,
	getWorkspaceDraftsVersion,
	type DraftItem
} from '$lib/workspaceDrafts.svelte'
import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
import { getRuntime, getSessionChatPeek } from './sessionRuntimeRegistry.svelte'
import { sessionHandEdits } from './sessionHandEdits.svelte'
import { buildDeployItems } from './sessionDeployModel'
import type { Session } from './sessionState.svelte'

/** The items a session changed: its chat's and its hand edits. Undefined for a chat that
 *  predates the tracking, which has no draft count rather than the whole workspace's. */
function sessionMask(session: Session): Set<string> | undefined {
	const runtime = getRuntime(session.id)
	const chatMask = runtime
		? runtime.manager.modifiedItems
		: getSessionChatPeek(session.id)?.modifiedItems
	if (!chatMask) return undefined
	return new Set([...chatMask, ...sessionHandEdits(session.id)])
}

/**
 * Pending drafts per listed session, counted as the session's changes bar counts them: the
 * user's drafts among the items the session changed. Reads each listed workspace's draft list
 * once, again when a draft is written or deployed there, when a listed session's turn ends
 * (its tools write drafts on the server) and when the window regains focus.
 */
export function useSessionDraftCounts(getSessions: () => Session[]) {
	const lists = new SvelteMap<string, DraftItem[]>()
	let generation = $state(0)

	// Only workspaces where some listed session changed an item can show a count. A string,
	// so a write to any listed session does not re-read every list.
	const workspacesKey = $derived(
		[
			...new Set(
				getSessions().flatMap((s) =>
					s.workspace_id && (sessionMask(s)?.size ?? 0) > 0 ? [s.workspace_id] : []
				)
			)
		]
			.sort()
			.join('\n')
	)

	// A turn ending in any listed session.
	const runningCount = $derived(
		getSessions().filter((s) => getRuntime(s.id)?.manager.loading).length
	)
	let lastRunning = 0
	$effect(() => {
		const running = runningCount
		if (running < lastRunning) generation++
		lastRunning = running
	})

	$effect(() => {
		// Returning to a tab fires both focus and visibilitychange: one read covers them.
		let pending: ReturnType<typeof setTimeout> | undefined
		const bump = () => {
			if (document.visibilityState !== 'visible' || pending) return
			pending = setTimeout(() => {
				pending = undefined
				generation++
			}, 300)
		}
		window.addEventListener('focus', bump)
		document.addEventListener('visibilitychange', bump)
		// Autosaves fire on every edit: only a draft appearing in or leaving the list changes a count.
		const off = UserDraftDbSyncer.onAnySaved((e) => {
			const list = lists.get(e.workspace)
			if (!list) return
			const listed = list.some((d) => d.kind === e.itemKind && d.path === e.path)
			if (listed === e.deleted) bump()
		})
		return () => {
			clearTimeout(pending)
			window.removeEventListener('focus', bump)
			document.removeEventListener('visibilitychange', bump)
			off()
		}
	})

	// The latest read per workspace wins, so a slow earlier response cannot overwrite it.
	const latest = new Map<string, number>()
	// What each workspace was last read at: a draft invalidation in one workspace re-reads
	// that one only, while the shared triggers (focus, a turn ending) re-read all.
	const readAt = new Map<string, { generation: number; version: number }>()
	$effect(() => {
		const gen = generation
		const listed = workspacesKey ? workspacesKey.split('\n') : []
		// A workspace that stops being listed missed the reads meanwhile: it reads again on return.
		for (const ws of [...readAt.keys()]) if (!listed.includes(ws)) readAt.delete(ws)
		for (const ws of listed) {
			const version = getWorkspaceDraftsVersion(ws)
			const last = readAt.get(ws)
			if (last && last.generation === gen && last.version === version) continue
			readAt.set(ws, { generation: gen, version })
			const seq = (latest.get(ws) ?? 0) + 1
			latest.set(ws, seq)
			getDraftItems(ws).then(
				(items) => {
					if (latest.get(ws) === seq) lists.set(ws, items)
				},
				() => {}
			)
		}
	})

	return {
		countFor(session: Session): number {
			const ws = session.workspace_id
			const draftItems = ws ? lists.get(ws) : undefined
			if (!draftItems || draftItems.length === 0) return 0
			const mask = sessionMask(session)
			if (!mask || mask.size === 0) return 0
			return buildDeployItems({ draftItems, mask }).filter((i) => i.hasDraft).length
		}
	}
}
