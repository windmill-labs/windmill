import { getDraftItems, type DraftItem } from '$lib/workspaceDrafts.svelte'
import { roleCanAuthor } from '$lib/editRights'
import { capabilitiesInWorkspace } from '$lib/operatorWriteRights'
import {
	checkDeployPermission,
	checkDeployRules,
	checkItemExists,
	deployPermissionForKind,
	getItemValue,
	type DeployPermission,
	type DeployResult
} from '$lib/utils_workspace_deploy'
import type { Kind } from '$lib/utils_deployable'
import {
	deployDraft,
	discardDraft,
	fetchDraftBaseStale,
	getDraftDiffValues,
	type DraftDeployResult,
	type ReviewFlowTriggers
} from '$lib/utils_draft_deploy'
import { untrack } from 'svelte'
import {
	buildDeployItems,
	deployPlanFor,
	diffBaseFor,
	discardPlanFor,
	maskOnlyCandidates,
	type DeployItem,
	type DeployPlanEntry
} from './sessionDeployModel'
import { maskKey } from './modifiedItemsMask'
import { sessionState } from './sessionState.svelte'
import { sendUserToast } from '$lib/toast'
import { logFeatureUsage } from '$lib/utils/featureUsage'
import { AssetService } from '$lib/gen'
import { PIPELINE_DRAFT_KIND, pipelineFolderFromBundlePath } from '$lib/pipelinePaths'

export type DeploymentStatus =
	| { status: 'loading' }
	| { status: 'failed'; op?: DeployPlanEntry['op']; error?: string; deployPath?: string }

// Reactive wrapper over the pure sessionDeployModel: owns the async draft list
// and builds the unified item list. The diff-value loader lives here too so both
// the tree and the diff column read one resolver. The dock is granular per-item
// deploy (deployRow/discardRow); batch flows and fork→parent promotion are the
// compare page's concern.

export interface SessionDeployModelArgs {
	workspaceId: string
	/** Called after a deploy/discard mutated workspace state. Lets the consumer
	 *  refresh ITS OWN data sources — without this, the bar shows stale counts
	 *  until the next turn end / tab refocus / reload. */
	onDataChanged?: () => void
	/** A draft deployed: the consumer owning the mask moves the item's entry to
	 *  its deployed path (`displayPath` — differs from the synthetic storage
	 *  `path` for draft-only items, which never exists deployed). */
	onItemDeployed?: (item: DeployItem) => void
	/** A draft was discarded: the chat's touch is undone — the consumer drops
	 *  the item's mask entry so a pre-existing deployed item doesn't keep
	 *  reading as this chat's "Deployed" edit. */
	onItemDiscarded?: (item: DeployItem) => void
	/** Chat-modified-items mask; undefined shows every draft. */
	mask?: Set<string>
	/** Deploys a pipeline folder's draft bundle, which no per-item deploy can: it
	 *  expands into the folder's scripts and triggers. */
	deployPipeline?: (folder: string) => Promise<DeployResult>
	reviewFlowTriggers?: ReviewFlowTriggers
	/** The session is in Use: its edits still show, but nothing deploys or discards. */
	readOnly?: boolean
}

const USE_MODE_REFUSAL: DeployPermission = {
	ok: false,
	reason: 'A session in Use mode deploys nothing. Switch it to Use & build to deploy.'
}

export interface DiffValues {
	before: unknown
	after: unknown
}

// A pipeline has no row of its own: it exists while its folder holds pipeline scripts.
async function itemExists(kind: Kind, path: string, workspace: string): Promise<boolean> {
	if (kind !== PIPELINE_DRAFT_KIND) return checkItemExists(kind, path, workspace)
	const folder = pipelineFolderFromBundlePath(path)
	if (!folder) return false
	const pipelines = await AssetService.listPipelineFolders({ workspace })
	return pipelines.some((p) => p.folder === folder)
}

/** The session's edits as its bar lists them, read once. */
export async function readDeployItems(
	workspaceId: string,
	mask: Set<string>
): Promise<DeployItem[]> {
	const draftItems = await getDraftItems(workspaceId)
	const keys = await Promise.all(
		maskOnlyCandidates({ draftItems, mask }).map((c) =>
			itemExists(c.deployKind, c.path, workspaceId).then(
				(exists) => (exists ? c.key : null),
				() => null
			)
		)
	)
	const existingKeys = new Set(keys.filter((k): k is string => !!k))
	return buildDeployItems({ draftItems, mask, existingKeys })
}

/** Resolves which mask-only candidates still exist in the session workspace
 *  (deployed) vs are gone (discarded drafts / deleted items) — the
 *  `existingKeys` input of `buildDeployItems`. Undefined while resolving, so
 *  deployed rows only appear once confirmed. Shared by the drawer model and the
 *  bar's dock counts. */
export function useExistingMaskKeys(
	getInput: () => Omit<Parameters<typeof buildDeployItems>[0], 'existingKeys'> & {
		workspaceId: string
	}
) {
	let existingKeys = $state<Set<string> | undefined>(undefined)
	// Existence is checked once per distinct candidate set; the signature avoids
	// re-firing while results stream back.
	let lastCandidateSig = ''
	// Bumped by refresh() to force a re-check even when the candidate set (the
	// effect's other dependency) is unchanged.
	let recheck = $state(0)
	$effect(() => {
		void recheck
		const { workspaceId, ...buildInput } = getInput()
		const cands = maskOnlyCandidates(buildInput)
		// The workspace is part of the identity: the same candidate keys in a
		// different workspace must re-check, not reuse the previous verdict.
		const sig =
			workspaceId +
			'|' +
			cands
				.map((c) => c.key)
				.sort()
				.join(',')
		untrack(() => {
			if (sig === lastCandidateSig) return
			lastCandidateSig = sig
			if (cands.length === 0) {
				existingKeys = new Set()
				return
			}
			// A mask-only item that was deployed still exists in the session
			// workspace; a discarded or deleted one doesn't.
			void Promise.all(
				cands.map((c) =>
					itemExists(c.deployKind, c.path, workspaceId)
						.then((exists) => (exists ? c.key : null))
						.catch(() => null)
				)
			).then((keys) => {
				// A slower batch for a superseded candidate set (or one voided by
				// reset()) must not overwrite the current result.
				if (sig !== lastCandidateSig) return
				existingKeys = new Set(keys.filter((k): k is string => !!k))
			})
		})
	})
	return {
		get keys() {
			return existingKeys
		},
		/** Force a fresh existence check (an item may have been deleted since).
		 *  Hard invalidate: current keys are dropped until the check resolves, so
		 *  rows derived from them disappear meanwhile — use on a fresh surface
		 *  (drawer open), not on a live one. */
		reset() {
			lastCandidateSig = ''
			existingKeys = undefined
		},
		/** Re-check while keeping the current keys (stale-while-revalidate), so a
		 *  live surface doesn't blank out during the round-trip. */
		refresh() {
			lastCandidateSig = ''
			recheck++
		}
	}
}

export function useSessionDeployModel(getArgs: () => SessionDeployModelArgs) {
	let draftItems = $state<DraftItem[]>([])
	let loading = $state(false)
	let error = $state<string | undefined>(undefined)

	// Mask keys confirmed to still exist → allowed to show as terminal deployed
	// rows (a discarded draft is a mask entry with no item, so it stays out).
	const existing = useExistingMaskKeys(() => ({
		draftItems,
		mask: getArgs().mask,
		workspaceId: getArgs().workspaceId
	}))

	// Optimistic knowledge from this model's own deploys: a deployed key exists
	// in the session workspace before the async existence check confirms it.
	// Without this a deployed row falls out of the list for ~1s, unmounting its
	// card.
	let deployedKeys = $state<ReadonlySet<string>>(new Set())

	const items = $derived.by(() => {
		const existingKeys =
			deployedKeys.size === 0 ? existing.keys : new Set([...(existing.keys ?? []), ...deployedKeys])
		return buildDeployItems({ draftItems, mask: getArgs().mask, existingKeys })
	})

	async function fetchDrafts() {
		loading = true
		error = undefined
		try {
			draftItems = await getDraftItems(getArgs().workspaceId)
		} catch (e) {
			console.error('Session deploy model: draft list failed', e)
			error = `Failed to load drafts: ${e}`
			draftItems = []
		} finally {
			loading = false
		}
	}

	/** (Re)fetch. Called on open. */
	function load() {
		// Re-check existence fresh (an item may have been deleted since last open).
		existing.reset()
		// Drop the optimistic bridge with it: it only covers the gap until the
		// fresh check resolves, and a stale entry would keep a since-deleted item
		// reading as deployed forever.
		deployedKeys = new Set()
		// Staleness can change between opens (a deploy elsewhere moves the head).
		staleFetched.clear()
		staleKeys = new Set()
		void fetchDrafts()
	}

	// ── Stale drafts (base ≠ deployed head) ──────────────────────────────────
	// A draft forked from a version that is no longer the deployed head: someone
	// deployed in between, so deploying the draft would silently revert them.
	// Same detection as the compare page; surfaced as a warning, deploy stays
	// allowed. Only own drafts on deployed script/flow/app items carry a base.
	let staleKeys = $state<ReadonlySet<string>>(new Set())
	const staleFetched = new Set<string>()
	$effect(() => {
		const list = items
		const ws = getArgs().workspaceId
		untrack(() => {
			for (const it of list) {
				if (!it.hasDraft || it.draftOnly || !it.mine) continue
				if (!['script', 'flow', 'app', 'raw_app'].includes(it.draftKind)) continue
				if (staleFetched.has(it.key)) continue
				staleFetched.add(it.key)
				void fetchDraftBaseStale(it.draftKind, it.path, ws).then((stale) => {
					if (stale) staleKeys = new Set(staleKeys).add(it.key)
				})
			}
		})
	})

	// ── Deploy permission ────────────────────────────────────────────────────
	// Preflight the shared checkDeployPermission for the session workspace so the
	// button disables with a reason instead of failing on click. `ok` defaults
	// true while resolving (fail-open).
	let deployPerm = $state<DeployPermission>({ ok: true })
	// `checkDeployPermission` refuses every role that cannot code, but flows.rs and apps.rs let one
	// that composes that kind deploy it, under the rules alone.
	let builder = $state<{ perm: DeployPermission; kinds: Kind[] } | undefined>(undefined)
	let deployPermFetchedFor = ''
	$effect(() => {
		const ws = getArgs().workspaceId
		untrack(() => {
			if (!ws || deployPermFetchedFor === ws) return
			deployPermFetchedFor = ws
			// Reset to fail-open for the new workspace and drop a stale resolution
			// (a slower fetch for the previous workspace must not gate this one).
			deployPerm = { ok: true }
			builder = undefined
			void checkDeployPermission(ws).then(async (perm) => {
				if (deployPermFetchedFor !== ws) return
				deployPerm = perm
				const caps = capabilitiesInWorkspace(ws)
				const kinds = (['flow', 'raw_app'] as const).filter((k) => roleCanAuthor(k, caps))
				if (perm.refusedBy === 'operator' && kinds.length) {
					const rules = await checkDeployRules(ws)
					if (deployPermFetchedFor === ws) builder = { perm: rules, kinds }
				}
			})
		})
	})

	function permissionFor(kind: Kind): DeployPermission {
		if (getArgs().readOnly) return USE_MODE_REFUSAL
		const caps = capabilitiesInWorkspace(getArgs().workspaceId)
		if (builder?.kinds.includes(kind)) return deployPermissionForKind(builder.perm, kind, caps)
		return deployPermissionForKind(deployPerm, kind, caps)
	}

	// ── Deploy execution ─────────────────────────────────────────────────────
	// Per-item transient deploy state (keyed by DeployItem.key): loading or
	// failed. Success has no status — the row's badge flipping to Deployed is
	// the feedback. Reassigned, not mutated.
	let deploymentStatus = $state<Record<string, DeploymentStatus>>({})
	let deploying = $state(false)

	function setStatus(key: string, s: DeploymentStatus | undefined) {
		const next = { ...deploymentStatus }
		if (s) next[key] = s
		else delete next[key]
		deploymentStatus = next
	}

	async function runPlan(entry: DeployPlanEntry): Promise<DraftDeployResult> {
		const cur = getArgs().workspaceId
		switch (entry.op) {
			case 'deploy_draft': {
				const folder =
					entry.draftKind === PIPELINE_DRAFT_KIND
						? pipelineFolderFromBundlePath(entry.path)
						: undefined
				const deployPipeline = getArgs().deployPipeline
				if (folder && deployPipeline) return deployPipeline(folder)
				return deployDraft(entry.draftKind, entry.path, cur, {
					draftOnly: entry.draftOnly,
					deployPath: entry.deployPath,
					expectedFlowDraftAt: entry.expectedFlowDraftAt,
					rawApp: entry.rawApp,
					reviewFlowTriggers: getArgs().reviewFlowTriggers
				})
			}
			case 'discard':
				return discardDraft(entry.draftKind, entry.path, cur, entry.draftOnly, entry.legacy)
		}
	}

	function refreshData() {
		void fetchDrafts()
		getArgs().onDataChanged?.()
	}

	/** Deploy (or discard) a single item; returns whether it succeeded. */
	async function deployOne(item: DeployItem, plan: DeployPlanEntry | undefined): Promise<boolean> {
		if (!plan || getArgs().readOnly) return false
		const discard = plan.op === 'discard'
		// Snapshot before the await: the user may switch sessions while the
		// deploy runs, and the event belongs to the initiating session.
		const initiatingSessionId = sessionState.currentSessionId
		const workspace = getArgs().workspaceId
		const rowKey = workspace + ':' + item.key
		// Don't attempt a deploy we know the user can't make (no write permission on
		// the path, or refused by the preflight for this kind) — the UI disables it
		// too; this is the guard behind that.
		if (!discard && (!item.canWrite || !permissionFor(item.deployKind).ok)) return false
		setStatus(rowKey, { status: 'loading' })
		deploying = true
		try {
			const res = await runPlan(plan)
			if (res.cleanupWarning) sendUserToast(res.cleanupWarning, true)
			setStatus(
				rowKey,
				res.success || res.canceled
					? undefined
					: { status: 'failed', op: plan.op, error: res.error, deployPath: plan.deployPath }
			)
			if (res.partial) {
				if (res.error) sendUserToast(res.error, true)
				if (res.partial === 'retained') {
					setStatus(workspace + ':' + maskKey(item.draftKind, item.displayPath), {
						status: 'failed',
						op: plan.op,
						error: res.error
					})
					getArgs().onItemDeployed?.(item)
				}
				refreshData()
			} else if (res.success) {
				if (discard) {
					getArgs().onItemDiscarded?.(item)
				} else {
					// Bridge under the DEPLOYED path's key too: the mask rewrite
					// (onItemDeployed) re-keys a synthetic-storage row to displayPath.
					deployedKeys = new Set(deployedKeys)
						.add(item.key)
						.add(maskKey(item.draftKind, item.displayPath))
					getArgs().onItemDeployed?.(item)
					logFeatureUsage('ai_session', 'deployed', {
						key: item.draftKind,
						entityId: initiatingSessionId,
						workspace
					})
				}
			}
			return res.success
		} finally {
			deploying = false
		}
	}

	/** Returns success so the UI can stage its post-deploy animation. */
	async function deployRow(item: DeployItem, deployPath?: string): Promise<boolean> {
		const plan = deployPlanFor(item, deployPath)
		const ok = await deployOne(deployPath ? { ...item, displayPath: deployPath } : item, plan)
		if (ok) refreshData()
		return ok
	}

	async function discardRow(item: DeployItem) {
		if (await deployOne(item, discardPlanFor(item))) refreshData()
	}

	// ── Diff values (one resolver for tree + column) ─────────────────────────
	async function loadDiffValues(item: DeployItem): Promise<DiffValues> {
		const pipelineFolder =
			item.draftKind === PIPELINE_DRAFT_KIND ? pipelineFolderFromBundlePath(item.path) : undefined
		if (pipelineFolder) {
			// Dynamic: the pipeline deploy module reaches every trigger kind's save utils.
			const { loadPipelineDraftDiff } = await import(
				'$lib/components/assets/AssetGraph/pipelineDeploy.svelte'
			)
			if (item.hasDraft) return loadPipelineDraftDiff(getArgs().workspaceId, pipelineFolder)
			return { before: undefined, after: undefined }
		}
		const base = diffBaseFor(item, getArgs().workspaceId)
		if (base.kind === 'draft') {
			const { deployed, draft } = await getDraftDiffValues(
				base.draftKind,
				item.path,
				base.workspaceId,
				base.draftOnly
			)
			return { before: base.draftOnly ? undefined : deployed, after: draft }
		}
		const v = await getItemValue(base.deployKind, base.path, base.workspaceId).catch(
			() => undefined
		)
		return { before: v, after: v }
	}

	return {
		get items() {
			return items
		},
		get loading() {
			return loading
		},
		get error() {
			return error
		},
		load,
		loadDiffValues,
		get deploying() {
			return deploying
		},
		statusOf(key: string): DeploymentStatus | undefined {
			return deploymentStatus[getArgs().workspaceId + ':' + key]
		},
		/** Whether a draft row's base is stale (deployed head moved since). */
		staleOf(key: string): boolean {
			return staleKeys.has(key)
		},
		/**
		 * Whether the user may deploy into the session workspace. Per-kind, because a
		 * direct-deployment lock never reaches schedules or triggers server-side — a row of
		 * that kind stays deployable while a script row does not.
		 */
		deployPermissionForKind(kind: Kind): DeployPermission {
			return permissionFor(kind)
		},
		/** The session is in Use, so discarding is refused as deploying is. */
		get readOnly() {
			return !!getArgs().readOnly
		},
		deployRow,
		discardRow
	}
}

export type SessionDeployModel = ReturnType<typeof useSessionDeployModel>
