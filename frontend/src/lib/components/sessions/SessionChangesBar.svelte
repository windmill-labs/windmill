<script lang="ts">
	import {
		Archive,
		Diff,
		ExternalLink,
		GitPullRequestClosed,
		MoveRight,
		Trash2
	} from 'lucide-svelte'
	import { SessionPanelState, drawnIn } from './sessionPanelState.svelte'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import SessionPanel from './SessionPanel.svelte'
	import SessionPanelButton, { type SessionPanelToken } from './SessionPanelButton.svelte'
	import SessionPanelGroup from './SessionPanelGroup.svelte'
	import SessionPinnedSection from './SessionPinnedSection.svelte'
	import SessionContextSection from './SessionContextSection.svelte'
	import { sessionContextLines } from './sessionContextLines'
	import { chatJobsAttention, type ChatJobsAttention } from '$lib/components/copilot/chat/shared'
	import type { PinnedMessage } from '$lib/components/copilot/chat/pinnedMessages'
	import type { AssistantSettingsSection } from '$lib/components/copilot/chat/AssistantSettingsModal.svelte'
	import { Button } from '$lib/components/common'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import SessionStatusPopover from './SessionStatusPopover.svelte'
	import WorkspaceFamilyPicker from './WorkspaceFamilyPicker.svelte'
	import {
		maybePremium,
		roleCapabilities,
		userStore,
		userWorkspaces,
		workspaceStore
	} from '$lib/stores'
	import { canCreateFork } from '$lib/utils/editInFork'
	import { isCloudHosted } from '$lib/cloud'
	import { tick, untrack } from 'svelte'
	import type { Session } from './sessionState.svelte'
	import { getRuntime } from './sessionRuntime.svelte'
	import { useSessionPermissions } from './sessionPermissions.svelte'
	import SessionDiffDrawer from './SessionDiffDrawer.svelte'
	import { useWorkspaceDrafts } from '$lib/workspaceDrafts.svelte'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { maskKey } from './modifiedItemsMask'
	import { removeHandEdit, renameHandEdit, sessionHandEdits } from './sessionHandEdits.svelte'
	import {
		badgeCounts,
		badgeOf,
		buildDeployItems,
		editsToken,
		type DeployItem
	} from './sessionDeployModel'
	import { useExistingMaskKeys } from './sessionDeployModel.svelte'
	import { previewTargetForDeployKind } from './sessionPreviewTabs.svelte'
	import { PIPELINE_DRAFT_KIND, pipelineFolderFromBundlePath } from '$lib/pipelinePaths'
	import type { PreviewTarget } from './previewRouter'
	import { ResourceService } from '$lib/gen'
	import { resource, watch } from 'runed'
	import JobsSegment from '$lib/components/copilot/chat/JobsSegment.svelte'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import ArtifactsSegment from '$lib/components/copilot/chat/artifacts/ArtifactsSegment.svelte'
	import { panelRowCaps } from './sessionPanelCaps'
	import { gitModelState } from '$lib/components/gitModel/gitModel.svelte'

	// What the session holds: the messages pinned in it, what its chat changed (pending
	// drafts and deployed items, reviewed in the session diff drawer), its artifacts, its
	// jobs and the assistant's context. All of it is listed in the session panel; above the
	// composer this only draws the banner of a session whose workspace is gone.
	let {
		session,
		onScreen,
		onMove,
		onCreateForkAndMove,
		onArchive,
		onDelete,
		panel
	}: {
		/** Where the session panel is drawn, and what it needs from the chat around it. */
		panel: {
			target: HTMLElement | undefined
			/** Where the panel's toggle is drawn, in the page header. */
			buttonTarget: HTMLElement | undefined
			/** Whether the chat column has room for the panel beside it. */
			docked: boolean
			/** The most the panel's place can be tall, in px; 0 until measured. */
			height: number
			/** Scrolls the transcript to the pin's message; false when it has no row there. */
			scrollToPin: (pin: PinnedMessage) => boolean
			openSettings?: (section: AssistantSettingsSection) => void
		}
		session: Session
		/** Whether this is the session the sessions page shows, with its route open. */
		onScreen: boolean
		onMove?: (workspaceId: string) => void
		onCreateForkAndMove?: (fork: {
			parent_workspace_id: string
			id: string
			name: string
		}) => void | Promise<void>
		onArchive?: () => void
		onDelete?: () => void
	} = $props()

	// Only meaningful once the session committed to a workspace (post first send).
	const committedId = $derived(session.workspace_id)
	const sessionWorkspace = $derived(
		committedId ? $userWorkspaces.find((w) => w.id === committedId) : undefined
	)
	const parentWorkspaceId = $derived(sessionWorkspace?.parent_workspace_id ?? undefined)
	const parentWorkspace = $derived(
		parentWorkspaceId ? $userWorkspaces.find((w) => w.id === parentWorkspaceId) : undefined
	)
	const isFork = $derived(!!parentWorkspaceId)

	// Same gate as the sidebar WorkspaceMenu. On cloud,
	// forking is a premium-only feature (backend caps it per paid seat).
	const forksAllowed = $derived(
		(!isCloudHosted() || $maybePremium) &&
			canCreateFork($userStore, $roleCapabilities) &&
			$workspaceStore !== 'admins'
	)

	const runtime = $derived(getRuntime(session.id))
	// A session in Use deploys and discards nothing, as its chat does not.
	const permissions = useSessionPermissions(
		() => committedId,
		() => runtime?.manager
	)

	// The chat's modified-items mask (`${UserDraftItemKind}:${storagePath}`).
	// undefined = legacy/untracked chat → fall back to showing every draft.
	// A Set (even empty) → filter to just this chat's items.
	// Plus the items the user edited by hand in the session's tabs, which are as much its
	// changes as the chat's are.
	const mask = $derived.by(() => {
		const chatMask = runtime?.manager.modifiedItems
		if (!chatMask) return undefined
		return new Set([...chatMask, ...sessionHandEdits(session.id)])
	})

	// Workspace Drafts (fetches on mount and on every Server-Draft invalidation);
	// scoped to the chat's mask inside the deploy model below.
	const drafts = useWorkspaceDrafts(() => committedId)

	// The committed workspace vanished from the user's list (deleted, archived,
	// or access revoked) — the session can't operate in it anymore.
	const isUnavailable = $derived(!!committedId && !sessionWorkspace)

	// The committed workspace is gone, so we can't read its parent to know if
	// it was a fork — fall back to the fork-id convention for the wording.
	const committedIsFork = $derived(committedId?.startsWith('wm-fork-') ?? false)

	// Full dock refresh: re-run existence checks + draft list. Both are
	// stale-while-revalidate — a hard reset would blank dockItems for the
	// round-trip, hiding the bar (and unmounting the drawer) mid-deploy.
	function refreshDock() {
		existing.refresh()
		drafts.refresh()
	}

	// Refresh the draft list when the AI finishes a turn (loading true → false):
	// tool calls may have created/edited/deleted items. Deploys happen
	// server-side, so the frontend only has this coarse signal.
	let wasLoading = $state(false)
	$effect(() => {
		const isLoading = runtime?.manager.loading ?? false
		if (wasLoading && !isLoading) refreshDock()
		wasLoading = isLoading
	})

	// Refresh when the user comes back to this view — covers edits made
	// elsewhere while we were away. Three signals: coming back on screen from
	// another session or page (the bar stays mounted meanwhile, so nothing else
	// refetches; the first time, mounting did), visibilitychange (another tab in
	// the same window) and window focus (a second browser window, where this
	// tab never goes hidden so visibilitychange never fires — e.g. deploying
	// from the full-page editor side by side).
	let shownBefore = false
	$effect(() => {
		if (!committedId || !onScreen) return
		if (shownBefore) untrack(refreshDock)
		shownBefore = true
		function refreshIfVisible() {
			if (document.visibilityState !== 'visible') return
			refreshDock()
		}
		document.addEventListener('visibilitychange', refreshIfVisible)
		window.addEventListener('focus', refreshIfVisible)
		return () => {
			document.removeEventListener('visibilitychange', refreshIfVisible)
			window.removeEventListener('focus', refreshIfVisible)
		}
	})

	// A hand edit in a session tab creates its draft outside any turn, so the turn-end refresh
	// above never sees it: re-read the list once a masked item's first draft lands.
	$effect(() => {
		if (!committedId) return
		const ws = committedId
		return UserDraftDbSyncer.onAnySaved((e) => {
			if (e.workspace !== ws || !mask?.has(maskKey(e.itemKind, e.path))) return
			if (drafts.items.some((d) => d.kind === e.itemKind && d.path === e.path)) return
			drafts.refresh()
		})
	})

	let diffDrawer: SessionDiffDrawer | undefined = $state(undefined)

	// Opening the drawer re-fetches its own data, so it can show fresher state
	// than the badge just clicked (e.g. "1 draft" that was deployed elsewhere in
	// the meantime). Re-sync the dock alongside so the two never disagree.
	function openDrawer(focusKey?: string) {
		refreshDock()
		diffDrawer?.open(focusKey)
	}

	// The dock counts are computed from the same pure model over this chat's
	// drafts; the readout mirrors the drawer's item states.
	// Existence check for mask-only (deployed) items — without it they'd be
	// dropped from the dock counts while the drawer (which runs the same check)
	// still shows them as Deployed.
	const existing = useExistingMaskKeys(() => ({
		draftItems: drafts.items,
		mask: committedId ? mask : undefined,
		workspaceId: committedId ?? ''
	}))
	const dockItems = $derived(
		committedId
			? buildDeployItems({ draftItems: drafts.items, mask, existingKeys: existing.keys })
			: []
	)
	const dockCounts = $derived(badgeCounts(dockItems))
	// A draft row says whether it is an agent's; a deployed row with no draft left is read for it.
	// Keyed on the joined paths so a re-derived list doesn't re-fetch.
	const resourcePaths = $derived(
		dockItems
			.filter((i) => i.deployKind === 'resource' && !i.hasDraft)
			.map((i) => i.path)
			.join('\n')
	)
	const agentPaths = resource(
		() => [committedId, resourcePaths] as const,
		async ([workspace, joined]) => {
			if (!workspace || !joined) return new Set<string>()
			const types = await Promise.all(
				joined.split('\n').map((path) =>
					ResourceService.getResource({ workspace, path, getDraft: true }).then(
						(r) => (r.resource_type === 'ai_agent' ? path : undefined),
						() => undefined
					)
				)
			)
			return new Set(types.filter((p) => p !== undefined))
		}
	)
	const isAgentRow = (item: DeployItem) =>
		item.agent || (item.deployKind === 'resource' && (agentPaths.current?.has(item.path) ?? false))

	// Deletion-only fork chat: the mask has entries but every one failed the
	// (resolved) existence check — the chat's edits were deletions, which have no
	// dock row by design. The pending fork→parent removal is still reviewable on
	// the compare page, so the bar must keep that doorway instead of vanishing.
	// Gated on a resolved check (undefined = still loading) so the bar doesn't
	// flash this state while deployed rows are being confirmed, and on isFork —
	// a non-fork deletion is immediate and final, with nothing left to review.
	const deletionOnly = $derived(
		isFork && (mask?.size ?? 0) > 0 && existing.keys !== undefined && dockItems.length === 0
	)
	// A Git model fork reaches live only through its review, never the compare page.
	const compareHref = $derived(
		committedId && !gitModelState(committedId)?.fork
			? `/forks/compare?workspace_id=${encodeURIComponent(committedId)}&mode=fork` +
					(session.chatId ? `&from_session=${encodeURIComponent(session.chatId)}` : '')
			: undefined
	)

	// One "Edits" bar for both fork and non-fork sessions, shown when this chat
	// edited anything. The fork's identity lives in the modal (SessionDiffDrawer's
	// title), not on the bar. Fork sessions still need the forking gate + a
	// resolvable fork/parent pair.
	const showBar = $derived(
		!!committedId &&
			(dockItems.length > 0 || deletionOnly) &&
			(!isFork || (forksAllowed && !!sessionWorkspace && !!parentWorkspace && !!parentWorkspaceId))
	)

	// Background jobs the chat started (rendered as the Jobs segment), and its artifacts.
	// Each section of the panel is absent while its side is empty.
	const jobs = $derived(runtime?.manager.backgroundJobs ?? [])
	const hasJobs = $derived(jobs.length > 0)
	const artifactCount = $derived(runtime?.manager.artifacts.artifacts.length ?? 0)
	const hasArtifacts = $derived(artifactCount > 0)

	// Drafts are what still needs action, so the label counts only them while any
	// are pending; once none are left it turns green and counts the deployed.
	const editsLabel = $derived(editsToken(dockCounts).label)

	// Routed on the storage `path` — the edit route's key, which for a draft-only
	// item is its `draft_<uuid>` path, not the friendly `displayPath`.
	function previewTargetFor(item: DeployItem): PreviewTarget | undefined {
		// `done` means this session already deployed it, so there is a deployed
		// version to show even though the row was built from a draft-only item.
		const draftOnly = item.draftOnly && !item.done
		if (isAgentRow(item) && !draftOnly) {
			return { type: 'page', href: `/agents/get/${item.path}`, label: rowLabel(item) }
		}
		return previewTargetForDeployKind(item.deployKind, item.path, draftOnly)
	}

	// The row's primary action is the preview; kinds the panel can't host fall back
	// to their diff.
	function openRow(item: DeployItem) {
		if (previewTargetFor(item)) openInPreview(item)
		else openDrawer(item.key)
	}

	function openInPreview(item: DeployItem) {
		const owner = runtime?.previewTabs
		const target = previewTargetFor(item)
		if (!owner || !target) return
		owner.open(target)
	}

	// A pipeline's bundle path (`f/<folder>/data_pipeline`) is an implementation
	// detail — name the folder, which is what its editor opens. Same call the
	// compare page makes.
	function rowLabel(item: DeployItem): string {
		if (item.deployKind === 'data_pipeline') {
			const folder = pipelineFolderFromBundlePath(item.path)
			if (folder) return `f/${folder}`
		}
		return item.displayPath
	}

	// In the panel the item's own name leads: it is what tells two rows of one folder apart,
	// and the narrow row cuts whatever comes last. A pipeline is named by its folder, which is
	// then the whole label.
	function nameAndFolder(item: DeployItem): [name: string, folder: string] {
		const label = rowLabel(item)
		const cut = item.deployKind === 'data_pipeline' ? -1 : label.lastIndexOf('/')
		return cut < 0 ? [label, ''] : [label.slice(cut + 1), label.slice(0, cut)]
	}

	const pinCount = $derived(runtime?.manager.pinnedMessages.length ?? 0)
	const contextLines = $derived(runtime ? sessionContextLines(runtime.manager) : [])
	/** Edits, artifacts and jobs belong to the session's workspace, so a session whose
	 * workspace is gone lists none of them. */
	const listsItems = $derived(
		!!committedId && !isUnavailable && (showBar || hasArtifacts || hasJobs)
	)
	// The Context section has a line in every session whose chat exists, so the panel and its
	// button are there for all of them.
	const panelHasContent = $derived(listsItems || contextLines.length > 0)
	const panelState = new SessionPanelState({
		docked: () => panel.docked,
		onScreen: () => onScreen,
		hasContent: () => panelHasContent
	})
	// The send path loads the skills and MCP servers the Context section lists, so the panel
	// of a session opened and not sent in yet loads them as it comes into view. Not mid-turn:
	// a refresh would invalidate the send's own, as AssistantSettingsModal's refresh explains.
	watch(
		[() => (panelState.visible ? runtime?.manager : undefined), () => committedId],
		([manager]) => {
			if (!manager || manager.loading || manager.sendInFlight) return
			void manager.refreshGlobalSkills()
			void manager.refreshMcpServers()
		}
	)
	// Read through a derived: `panel` is a new object each time the panel opens or closes, and
	// drawing an element again takes the focus and the scroll position out of it.
	const panelTarget = $derived(panel.target)
	const panelButtonTarget = $derived(panel.buttonTarget)

	function jumpToPin(pin: PinnedMessage): boolean {
		const found = panel.scrollToPin(pin)
		if (found) logFeatureUsage('ai_session', 'panel', { key: 'jump', workspace: committedId })
		// Drawn over the transcript, the panel would cover the message it jumped to.
		if (found && panelState.floating) panelState.setOpen(false)
		return found
	}

	let panelToggle = $state<HTMLElement | undefined>(undefined)
	let sessionPanel = $state<SessionPanel | undefined>(undefined)
	async function togglePanel() {
		const opens = !panelState.drawn
		const opensPopover = panelState.floating && opens
		panelState.toggle()
		if (opens) {
			logFeatureUsage('ai_session', 'panel', {
				key: panelState.floating ? 'open_floating' : 'open_docked',
				workspace: committedId
			})
		}
		if (!opensPopover) return
		await tick()
		sessionPanel?.focus()
	}

	const jobsAttention = $derived(listsItems ? chatJobsAttention(jobs) : undefined)

	const JOBS_IN_WORDS: Record<ChatJobsAttention, string> = {
		suspended: 'waiting for approval',
		running: 'running',
		queued: 'queued',
		failure: 'failed',
		success: 'succeeded'
	}
	const plural = (n: number, word: string) => `${n} ${word}${n === 1 ? '' : 's'}`

	// The jobs the attention status speaks of: the live ones, or the finished ones not yet seen.
	const concernedJobs = $derived(
		jobsAttention === undefined
			? 0
			: jobs.filter((j) =>
					jobsAttention === 'queued'
						? j.status === 'queued' || j.status === 'scheduled'
						: j.status === jobsAttention && !j.reviewed
				).length
	)

	function jobsInWords(): string {
		const total = plural(jobs.length, 'job')
		if (!jobsAttention) return total
		const words = JOBS_IN_WORDS[jobsAttention]
		return concernedJobs === jobs.length
			? `${total} ${words}`
			: `${total} (${concernedJobs} ${words})`
	}

	// On the panel's button, open or closed, so toggling the panel doesn't change its width.
	// Pins, deployed edits and seen jobs are at rest and add nothing; drafts and artifacts are
	// what the session made for the user.
	const panelTokens = $derived.by((): SessionPanelToken[] => {
		if (!listsItems) return []
		const tokens: SessionPanelToken[] = []
		if (showBar && dockCounts.draft > 0) tokens.push({ kind: 'drafts', count: dockCounts.draft })
		if (hasArtifacts) tokens.push({ kind: 'artifacts', count: artifactCount })
		if (jobsAttention) tokens.push({ kind: 'jobs', attention: jobsAttention, count: concernedJobs })
		return tokens
	})

	// The rows each list shows before its "Show N more": as many as the panel's height holds
	// once the Context group, the headings and the card's padding are taken out.
	let contextHeight = $state(0)
	const listsRoom = $derived(
		panel.height -
			(panelState.floating ? 0 : 8) -
			34 -
			24 -
			(contextLines.length > 0 ? contextHeight + 20 : 0)
	)
	const rowCaps = $derived.by(() => {
		const lists = !!committedId && !isUnavailable
		const editsShown = lists && showBar && !(deletionOnly && compareHref)
		const [pins, edits, artifacts, jobRows] = panelRowCaps(
			[
				// Pins wrap to two lines.
				{ count: pinCount, rowPx: 44 },
				{ count: editsShown ? dockItems.length : 0, rowPx: 28, extraPx: 40 },
				{ count: lists ? artifactCount : 0, rowPx: 28 },
				{ count: lists ? jobs.length : 0, rowPx: 28 }
			],
			listsRoom
		)
		return { pins, edits, artifacts, jobs: jobRows }
	})

	// The button names only what needs a look; its tooltip gives everything.
	const panelSummary = $derived.by(() => {
		const parts: string[] = []
		if (pinCount > 0) parts.push(plural(pinCount, 'pinned message'))
		if (listsItems) {
			if (showBar && !deletionOnly) parts.push(editsLabel)
			if (hasArtifacts) parts.push(plural(artifactCount, 'artifact'))
			if (hasJobs) parts.push(jobsInWords())
		}
		return parts.join(' · ')
	})
</script>

{#snippet reviewAndDeploy()}
	<!-- inline-flex: a Button is as wide as its box. -->
	<div class="inline-flex">
		<Button
			variant="default"
			unifiedSize="sm"
			startIcon={{ icon: Diff }}
			onClick={() => openDrawer()}
		>
			{dockCounts.draft > 1 ? 'Review all drafts' : 'Review draft'}
		</Button>
	</div>
{/snippet}

{#snippet editsList()}
	<SessionStatusPopover
		label={editsLabel}
		title="Edited this session"
		items={dockItems}
		itemKey={(item) => item.key}
		rowTitle={(item) =>
			previewTargetFor(item) ? `Open ${rowLabel(item)} in preview` : rowLabel(item)}
		onPick={openRow}
		inline
		inlineLimit={rowCaps.edits}
		footer={dockCounts.draft > 0 ? reviewAndDeploy : undefined}
	>
		{#snippet row(item)}
			{@const [name, folder] = nameAndFolder(item)}
			<RowIcon kind={isAgentRow(item) ? 'agent' : item.deployKind} path={item.path} size={14} />
			<!-- The folder follows the name only while a readable part of it fits: narrower than
			     that it wraps to a second line, which the one-line height cuts off. -->
			<span
				class="flex h-4 min-w-0 flex-1 flex-wrap items-baseline gap-x-2 overflow-hidden whitespace-nowrap font-mono font-normal"
			>
				<span class="max-w-full truncate text-primary">{name}</span>
				{#if folder}
					<span class="min-w-14 shrink grow basis-14 truncate text-2xs text-tertiary">
						{folder}
					</span>
				{/if}
			</span>
		{/snippet}
		{#snippet status(item)}
			{#if badgeOf(item) === 'draft'}
				<Badge small color="indigo">
					{item.draftOnly ? 'Draft only' : 'Draft'}
				</Badge>
			{:else}
				<Badge small color="green">Deployed</Badge>
			{/if}
		{/snippet}
		{#snippet actions(item)}
			<Button
				unifiedSize="xs"
				variant="subtle"
				title="Review & deploy"
				startIcon={{ icon: Diff }}
				onClick={() => openDrawer(item.key)}
			>
				Diff
			</Button>
		{/snippet}
	</SessionStatusPopover>
{/snippet}

{#if committedId && isUnavailable}
	<!-- Committed workspace is no longer in the user's list (deleted, archived,
	     or access revoked). Surface an actionable banner: move the session
	     to a still-valid workspace, or discard it (archive / delete). The
	     chat input is disabled by SessionWrapper while this is shown. Shown even
	     for an archived session — unarchiving in place can't help when the
	     workspace is gone, so move/discard is the only real recovery path. -->
	<div class="flex flex-col gap-2 py-2 px-3 text-xs border rounded-md bg-surface-tertiary">
		<div class="flex flex-row items-start gap-2">
			<GitPullRequestClosed class="w-4 h-4 shrink-0 text-tertiary mt-0.5" />
			<div class="flex flex-col min-w-0 flex-1">
				<span class="text-primary font-medium"
					>The {committedIsFork ? 'fork' : 'workspace'} has been archived or deleted</span
				>
				<span class="text-2xs text-tertiary">
					Move this session to another workspace, or discard it.
					<span class="font-mono text-tertiary" title={committedId}>{committedId}</span>
				</span>
			</div>
		</div>
		<div class="flex flex-row items-center justify-end gap-1.5">
			<WorkspaceFamilyPicker
				onPick={(workspaceId) => onMove?.(workspaceId)}
				onCreateFork={async (fork) => {
					await onCreateForkAndMove?.(fork)
				}}
				createForkCaption="Created immediately and the session moved into it."
			>
				{#snippet trigger()}
					<Button variant="default" unifiedSize="sm" startIcon={{ icon: MoveRight }}>
						Move to workspace
					</Button>
				{/snippet}
			</WorkspaceFamilyPicker>
			<Button
				variant="default"
				unifiedSize="sm"
				startIcon={{ icon: Archive }}
				dropdownItems={[{ label: 'Delete', icon: Trash2, onClick: () => onDelete?.() }]}
				onclick={() => onArchive?.()}
			>
				Archive
			</Button>
		</div>
	</div>
{/if}

{#if panelHasContent}
	<div bind:this={panelToggle} class="inline-flex" {@attach drawnIn(() => panelButtonTarget)}>
		<SessionPanelButton
			open={panelState.drawn}
			tokens={panelTokens}
			summary={panelSummary}
			onToggle={togglePanel}
		/>
	</div>
{/if}
<!-- Beside the chat the card keeps the chat column's own margins; over it, the place it is
     drawn in positions it. -->
<div
	class="flex min-h-0 flex-col items-end {panelState.drawn && !panelState.floating
		? 'pr-4 pt-2'
		: ''}"
	{@attach drawnIn(() => panelTarget)}
>
	<SessionPanel
		bind:this={sessionPanel}
		open={panelState.drawn}
		floating={panelState.floating}
		toggle={panelToggle}
		onToggle={() => panelState.toggle()}
	>
		<!-- The lists follow one another without headings: their rows say what they are. -->
		<SessionPanelGroup heading="In this session" scroll>
			<div class="flex flex-col gap-3">
				<SessionPinnedSection onJump={jumpToPin} limit={rowCaps.pins} />
				{#if committedId && !isUnavailable}
					{#if showBar}
						{#if deletionOnly && compareHref}
							<!-- Deleted items have no row to review in the drawer: the fork→parent removal
							     is reviewed on the compare page. -->
							<a
								href={compareHref}
								target="_blank"
								rel="noopener noreferrer"
								class="-mx-2 flex items-center gap-2 rounded-md px-2 py-1 text-xs text-primary hover:bg-surface-hover"
							>
								<span class="min-w-0 flex-1">Deletions, reviewed on the compare page</span>
								<ExternalLink class="h-3 w-3 shrink-0 text-tertiary" />
							</a>
						{:else}
							{@render editsList()}
						{/if}
					{/if}
					{#if hasArtifacts}
						<ArtifactsSegment inline inlineLimit={rowCaps.artifacts} />
					{/if}
					{#if hasJobs}
						<JobsSegment
							inline={{ open: panelState.visible, requestOpen: () => panelState.setOpen(true) }}
							inlineLimit={rowCaps.jobs}
						/>
					{/if}
				{/if}
				{#if pinCount === 0 && !listsItems && dockItems.length === 0}
					<p class="py-0.5 text-2xs font-normal text-hint">
						Pins, edits and artifacts will appear here.
					</p>
				{/if}
			</div>
		</SessionPanelGroup>
		{#if contextLines.length > 0}
			<div class="shrink-0" bind:offsetHeight={contextHeight}>
				<SessionContextSection lines={contextLines} onOpenSettings={panel.openSettings} />
			</div>
		{/if}
	</SessionPanel>
</div>

<!-- Mounted independently of the bar: a transient dip of the dock counts to
     zero (mid-refresh after a deploy) must not unmount an open drawer. -->
{#if committedId && !isUnavailable}
	<SessionDiffDrawer
		bind:this={diffDrawer}
		workspaceId={committedId}
		{parentWorkspaceId}
		chatId={session.chatId}
		keys={mask}
		agentPaths={agentPaths.current}
		onDataChanged={refreshDock}
		onItemDeployed={(item) => {
			void runtime?.manager.renameModifiedItem(item.draftKind, item.path, item.displayPath)
			renameHandEdit(session.id, item.draftKind, item.path, item.displayPath)
		}}
		onItemDiscarded={(item) => {
			void runtime?.manager.removeModifiedItem(item.draftKind, item.path)
			removeHandEdit(session.id, item.draftKind, item.path)
			const folder = pipelineFolderFromBundlePath(item.path)
			if (item.draftKind === PIPELINE_DRAFT_KIND && folder)
				void runtime?.forgetPipelineDrafts(folder)
		}}
		deployPipeline={runtime?.deployPipeline}
		readOnly={permissions.readOnly}
	/>
{/if}
