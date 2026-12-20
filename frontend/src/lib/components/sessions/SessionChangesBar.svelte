<script lang="ts">
	import {
		Archive,
		Diff,
		ExternalLink,
		GitPullRequestClosed,
		MoveRight,
		Trash2
	} from 'lucide-svelte'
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
	import { untrack } from 'svelte'
	import type { Session } from './sessionState.svelte'
	import { getRuntime } from './sessionRuntime.svelte'
	import { useSessionPermissions } from './sessionPermissions.svelte'
	import SessionDiffDrawer from './SessionDiffDrawer.svelte'
	import { TOKEN_TRIGGER_CLASS } from './SessionStatusToken.svelte'
	import { useWorkspaceDrafts } from '$lib/workspaceDrafts.svelte'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { maskKey } from './modifiedItemsMask'
	import { removeHandEdit, renameHandEdit, sessionHandEdits } from './sessionHandEdits.svelte'
	import {
		badgeCounts,
		badgeOf,
		buildDeployItems,
		deployItemLabel,
		editsToken,
		type DeployItem
	} from './sessionDeployModel'
	import { useExistingMaskKeys } from './sessionDeployModel.svelte'
	import { previewTargetForDeployKind, whereIs } from './sessionPreviewTabs.svelte'
	import { PIPELINE_DRAFT_KIND, pipelineFolderFromBundlePath } from '$lib/pipelinePaths'
	import { resolvePreviewTab, type PreviewTarget } from './previewRouter'
	import { ResourceService } from '$lib/gen'
	import { resource } from 'runed'
	import JobsSegment from '$lib/components/copilot/chat/JobsSegment.svelte'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import ArtifactsSegment from '$lib/components/copilot/chat/artifacts/ArtifactsSegment.svelte'

	// Unified session bar: surfaces what the CURRENT chat changed — pending
	// drafts and deployed items — as one count badge per status that opens the
	// session diff drawer.
	let {
		session,
		onScreen,
		onMove,
		onCreateForkAndMove,
		onArchive,
		onDelete
	}: {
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
	const compareHref = $derived(
		committedId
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

	// Background jobs the chat started (rendered as the Jobs segment). The session
	// bar shows if there are edits OR jobs; each segment hides when its side is empty.
	const hasJobs = $derived((runtime?.manager.backgroundJobs.length ?? 0) > 0)
	const hasArtifacts = $derived((runtime?.manager.artifacts.artifacts.length ?? 0) > 0)

	// Drafts are what still needs action, so the token counts only them while any
	// are pending; once none are left it turns green and counts the deployed.
	const editsLabel = $derived(editsToken(dockCounts).label)
	let editsOpen = $state(false)

	// When the only draft is already on screen, picking its row would reopen the same editor.
	const visibleFlow = $derived.by(() => {
		const [item] = dockItems
		if (
			!mask ||
			dockItems.length !== 1 ||
			item.deployKind !== 'flow' ||
			!item.mine ||
			badgeOf(item) !== 'draft'
		)
			return
		const tab = runtime?.previewTabs.displayedTab
		if (!tab) return
		const slot = resolvePreviewTab(whereIs(tab))
		if (slot.kind !== 'editor' || slot.editorKind !== 'flow' || slot.path !== item.path) return
		const editor = runtime?.flowCell(item.path).slot
		if (editor?.loadedWorkspace === committedId && editor?.loadedPath === item.path) return item
	})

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

	// Trailing action; unlike a row pick it isn't routed through the popover's
	// own close, so it dismisses the popover itself.
	function openDiff(item: DeployItem) {
		editsOpen = false
		openDrawer(item.key)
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
		return deployItemLabel(item)
	}

	// Only draft-vs-deployed drives the color: stale/failed live in the drawer's
	// deploy model, not here.
	const editsColorClass = $derived(editsToken(dockCounts).class)
</script>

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
{:else if committedId && (showBar || hasArtifacts || hasJobs)}
	<div class="flex items-center gap-3 rounded-md border bg-surface-tertiary px-2 py-2 text-xs">
		{#if showBar}
			{#if deletionOnly && compareHref}
				<!-- Deleted items have no drawer row, so this token links to the compare
				     page (where the fork→parent removal is reviewed) rather than opening
				     a popover. -->
				<a
					href={compareHref}
					target="_blank"
					rel="noopener noreferrer"
					title="This chat's edits were deletions — review and promote them on the compare page"
					class={TOKEN_TRIGGER_CLASS}
				>
					<span class="truncate font-normal text-secondary">Edits</span>
					<ExternalLink class="h-3 w-3 shrink-0 text-tertiary" />
				</a>
			{:else if visibleFlow}
				{@const item = visibleFlow}
				<Button
					unifiedSize="xs"
					variant="subtle"
					wrapperClasses="min-w-0"
					btnClasses="min-w-0"
					startIcon={{ icon: Diff }}
					title="Review the last saved draft of {rowLabel(item)}"
					onClick={() => openDrawer(item.key)}
				>
					<span class="truncate">Review saved draft</span>
				</Button>
			{:else}
				<SessionStatusPopover
					bind:open={editsOpen}
					label={editsLabel}
					title="Edited this session"
					items={dockItems}
					itemKey={(item) => item.key}
					rowTitle={(item) =>
						previewTargetFor(item) ? `Open ${rowLabel(item)} in preview` : rowLabel(item)}
					onPick={openRow}
					triggerClass={`${TOKEN_TRIGGER_CLASS} ${editsColorClass}`}
					widthClass="w-96"
					maxHeightClass="max-h-[min(9rem,50vh)]"
				>
					{#snippet row(item)}
						<RowIcon
							kind={isAgentRow(item) ? 'agent' : item.deployKind}
							path={item.path}
							size={14}
						/>
						<span class="min-w-0 flex-1 truncate font-mono font-normal text-primary">
							{rowLabel(item)}
						</span>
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
							onClick={() => openDiff(item)}
						>
							Diff
						</Button>
					{/snippet}
					{#snippet footer()}
						<button
							type="button"
							data-status-row
							class="flex w-full items-center gap-2 py-1 pl-3 pr-3 text-left font-normal hover:bg-surface-hover focus:bg-surface-hover focus:outline-none"
							onclick={() => {
								editsOpen = false
								openDrawer()
							}}
						>
							<Diff size={14} class="shrink-0 text-tertiary" />
							<span class="min-w-0 flex-1 truncate text-secondary">Review & deploy all</span>
						</button>
					{/snippet}
				</SessionStatusPopover>
			{/if}
		{/if}
		{#if hasArtifacts}
			<ArtifactsSegment />
		{/if}
		{#if hasJobs}
			<JobsSegment />
		{/if}
	</div>
{/if}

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
