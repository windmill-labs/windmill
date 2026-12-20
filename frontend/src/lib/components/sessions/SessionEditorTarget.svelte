<script lang="ts">
	import { setContext, untrack, type Snippet } from 'svelte'
	import { Loader2 } from 'lucide-svelte'
	import type { WorkspaceItem } from '$lib/components/workspacePicker'
	import { UserDraft } from '$lib/userDraft.svelte'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { armRestartOnFirstInteraction } from '$lib/userDraftToast'
	import type { SessionRuntime, SessionTargetKind } from './sessionRuntime.svelte'
	import { useUserDraftSync, type DraftSyncCodec } from './useUserDraftSync.svelte'
	import { recordHandEdit } from './sessionHandEdits.svelte'
	import { makeFlowCodec, makeScriptCodec, makeRawAppCodec } from './sessionDraftCodecs'
	import { itemDisplayName } from './previewRouter'
	import { isMintedDraftPath } from '$lib/itemPath'
	import SessionItemNotFound from './SessionItemNotFound.svelte'
	import { setEditorStoragePath } from '../editorStoragePathContext'
	import { setOperatingWorkspace } from '../operatingWorkspace.svelte'
	import DraftSyncConflictModal from '../common/confirmationModal/DraftSyncConflictModal.svelte'

	let {
		runtime,
		kind,
		path,
		workspaceId,
		effectivePath,
		editor,
		onNavigate,
		isActiveSession = true,
		isActiveTab = true,
		newRawApp = false,
		isNew = undefined
	}: {
		runtime: SessionRuntime
		kind: SessionTargetKind
		path: string
		workspaceId: string
		/**
		 * The path the live-editor draft should resolve to (the loaded item's own
		 * path, which may differ from the storage `path` when a draft renames it).
		 * A getter so the registration tracks it as the store settles.
		 */
		effectivePath: () => string
		/** The heavy editor for this kind; remounted on a data-ready target swap. */
		editor: Snippet
		onNavigate?: (item: WorkspaceItem) => void
		/** A warm-but-hidden session must not claim the live-editor slot. */
		isActiveSession?: boolean
		/**
		 * Only the visible editor tab claims the workspace's single live-editor slot
		 * (one per (workspace, kind)); with several editors open at once, a hidden
		 * tab must not, else chat actions resolve to the wrong item's path.
		 */
		isActiveTab?: boolean
		/** A raw app the new-app builder just started: when nothing exists at `path` yet
		 * the editor opens on the starter template. */
		newRawApp?: boolean
		/** Whether the item is still the template a new-item builder started it on. */
		isNew?: () => boolean
	} = $props()

	// Mark this subtree as the session side panel: editors below detect the
	// context to hide their own AI entry points (an AI button here would nest
	// sessions), and chat-aware components resolve the session's scoped manager
	// instead of the app singleton. The value is captured at init — a reused
	// component instance keeps the first runtime's manager — so descendants may
	// rely on its presence, not its identity.
	setContext('aiChatManager', runtime.manager)
	setOperatingWorkspace(() => workspaceId)

	// This tab's storage path, for the editor below: several tabs are mounted at
	// once and only this one knows which item each is open on.
	setEditorStoragePath(() => path)

	// This tab's own editor cell (per (kind, path)); several tabs can be live at once.
	const cell = $derived(
		kind === 'flow'
			? runtime.flowCell(path)
			: kind === 'script'
				? runtime.scriptCell(path)
				: runtime.rawAppCell(path)
	)
	const slot = $derived(cell.slot)

	function triggerLoad(force = false): Promise<void> {
		if (kind === 'flow') return runtime.loadFlow(workspaceId, path, force)
		if (kind === 'script') return runtime.loadScript(workspaceId, path, force)
		return runtime.loadRawApp(workspaceId, path, force, false, newRawApp)
	}

	// The loaders prefer a local draft to the server's, so the refused edit goes first. Sync stays
	// off through the reload: saving what was just loaded would bump the draft's timestamp and
	// get the other writer's next autosave refused.
	async function loadFromServer(): Promise<void> {
		UserDraft.stopSync(kind, path, { workspace: workspaceId })
		UserDraftDbSyncer.dropPending({ workspace: workspaceId, itemKind: kind, path })
		UserDraft.forgetLocal(kind, path, { workspace: workspaceId })
		try {
			await triggerLoad(true)
		} finally {
			armRestartOnFirstInteraction(workspaceId, kind, path)
		}
	}

	function buildCodec(): DraftSyncCodec<any> {
		if (kind === 'flow')
			return makeFlowCodec(
				runtime.flowCell(path).store,
				runtime.flowCell(path).stateStore,
				workspaceId
			)
		if (kind === 'script') return makeScriptCodec(runtime.scriptCell(path).store, () => path)
		return makeRawAppCodec(runtime.rawAppCell(path).store)
	}
	// Rebuilds when `path` changes so the sync always binds this tab's current
	// cell: retargeting the tab (in-editor link / breadcrumb) swaps `path` without
	// remounting, and each codec closes over one cell's store.
	const codec = $derived(buildCodec())

	$effect(() => {
		if (workspaceId && path) {
			untrack(() => void triggerLoad())
		}
	})

	// The runtime cell (store + `loadedPath`) outlives this component, so a draft
	// changed while unmounted (workspace edit, other device) would be masked by
	// `triggerLoad`'s early-return on the stale `loadedPath`. Invalidate it on
	// teardown so the next mount re-fetches as a clean first load.
	$effect(() => {
		const c = cell
		const p = path
		const w = workspaceId
		return () => {
			if (c.slot.loadedPath === p && c.slot.loadedWorkspace === w) c.slot.loadedPath = undefined
		}
	})

	// Mark this editor as the live editor draft for the session's workspace so
	// the chat's `isLiveDraft` hint / `discard_local_draft` tool resolve to this
	// path — same registration the regular edit pages do. Only the visible tab of
	// the active session claims the (workspace, kind) slot (see prop docs).
	$effect(() => {
		if (!workspaceId || !path) return
		if (!isActiveSession || !isActiveTab) return
		UserDraft.setLiveEditorDraft({
			workspace: workspaceId,
			itemKind: kind,
			storagePath: path,
			effectivePath: effectivePath(),
			isNew: isNew?.() ?? false
		})
		return () => UserDraft.clearLiveEditorDraft(kind, { workspace: workspaceId, storagePath: path })
	})

	useUserDraftSync({
		path: () => path,
		workspace: () => workspaceId,
		ready: () => slot.loadedPath === path,
		codec: () => codec,
		// A hand edit is the session's change as much as a chat edit is, so its changes bar lists it.
		onSaved: (itemKind, p) => recordHandEdit(runtime.sessionId, itemKind, p)
	})

	// Stamp the tab's friendly label once this editor's cell knows how to name the
	// item. The page can't read the runtime cell reactively (it lives outside the
	// page's reactive root), but this editor — handed `runtime` as a prop — can,
	// so it mirrors the name onto the tab model the page does observe. The item's
	// summary names it whenever it has one; failing that, a never-deployed item
	// still parked at a `…/draft_<uuid>` storage path falls back to its typed/auto
	// name, and anything else to the plain location label.
	$effect(() => {
		// Only once the item has landed: stamping empty-handed off an unloaded cell
		// would claim the tab from the listing-based name the page shows meanwhile.
		if (slot.loadedPath !== path) return
		const v = cell.store.val as { path?: string; draft_path?: string; summary?: string } | undefined
		const friendly = v?.draft_path ?? v?.path
		const label =
			itemDisplayName(path, friendly, v?.summary) ??
			(kind === 'flow' && isMintedDraftPath(path) ? 'Flow draft' : undefined)
		// The full staged path rides along whenever it differs from the tab's
		// route (storage) path — not just when it yielded a label: a DEPLOYED
		// item with a staged rename is also regrouped under the typed folder by
		// the picker tree (via the live-draft overlay's `draftPath`), so the
		// breadcrumb picker needs it to scope where the item is displayed.
		const staged = friendly && friendly !== path ? friendly : undefined
		runtime.previewTabs.setEditorFriendlyLabel({ kind, path }, label, staged)
	})

	// Debounced loading affordance for a breadcrumb swap: while the loaded path
	// lags the requested `path` (data not landed), keep the old editor visible
	// for ~150ms, then dim it under a spinner. Cleared the moment the load
	// settles. The first-load / force-reload window (loadedPath === undefined)
	// uses the un-debounced branch in the markup instead.
	let showOverlay = $state(false)
	$effect(() => {
		const stale = slot.loadedPath !== undefined && slot.loadedPath !== path
		showOverlay = false
		if (!stale) return
		const t = setTimeout(() => (showOverlay = true), 150)
		return () => clearTimeout(t)
	})
</script>

{#snippet loadingOverlay(asOverlay: boolean)}
	<div
		class="flex items-center justify-center text-secondary {asOverlay
			? 'absolute inset-0 z-10 bg-surface/70'
			: 'h-full w-full bg-surface'}"
	>
		<Loader2 size={20} class="animate-spin" />
	</div>
{/snippet}

{#if isActiveSession}
	<!-- Not only the visible tab: a conflict in a hidden one also refuses a move of the session. -->
	<DraftSyncConflictModal
		query={{ workspace: workspaceId, itemKind: kind, path }}
		onLoadFromServer={loadFromServer}
		getLocalDraft={() =>
			$state.snapshot(
				codec.storeToDraft(UserDraft.get(kind, path, { workspace: workspaceId }) as any)
			)}
	/>
{/if}

{#if slot.notFound && slot.loadedPath !== path}
	<!-- notFound-on-mismatch: the requested target 404'd. Covers first load and a
	     failed switch (where loadedPath still points at the previous target). -->
	<SessionItemNotFound {kind} {path} {onNavigate} />
{:else if slot.loadedPath === undefined}
	<!-- First load OR force-reload (loadedPath: B → undefined → B): no editor is
	     mounted, so the editor's deferred Monaco init can't race a teardown. -->
	{@render loadingOverlay(false)}
{:else}
	<!-- Breadcrumb swap (A → B): loadedPath stays A here, so editor A remains
	     visible until B lands; {#key} then remounts to B and its descendants
	     (e.g. Path.svelte's meta) re-derive from the new target. -->
	{#key slot.loadedPath}
		{@render editor()}
	{/key}
	{#if showOverlay}
		{@render loadingOverlay(true)}
	{/if}
{/if}
