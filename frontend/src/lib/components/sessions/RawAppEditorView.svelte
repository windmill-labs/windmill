<script lang="ts">
	import { untrack } from 'svelte'
	import { goto } from '$lib/navigation'
	import { sendUserToast } from '$lib/toast'
	import { UserDraft } from '$lib/userDraft.svelte'
	import { sameAppIcon, type AppIcon } from '$lib/components/apps/appIcon'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import RawAppTemplatePicker, {
		type RawAppBuildMode,
		type RawAppTemplatePickerResult
	} from '$lib/components/raw_apps/RawAppTemplatePicker.svelte'
	import { runtimeRawAppToDraft } from './appDraftCodec'
	import ViewportOverlays from '$lib/components/common/ViewportOverlays.svelte'
	import { withWorkspaceParam } from './sessionMode.svelte'
	import RawAppEditor from '$lib/components/raw_apps/RawAppEditor.svelte'
	import DiffDrawer from '$lib/components/DiffDrawer.svelte'
	import type { WorkspaceItem } from '$lib/components/workspacePicker'
	import { removeSession, type SessionRuntime } from './sessionRuntime.svelte'
	import {
		BUILDER_FRAMEWORK_TEMPLATES,
		FRAMEWORK_TEMPLATES,
		STARTER_RUNNABLES
	} from '$lib/components/raw_apps/templates'
	import SessionEditorTarget from './SessionEditorTarget.svelte'
	import { runResetToDeployed } from '$lib/userDraftToast'
	import { invalidateWorkspaceDrafts } from '$lib/workspaceDrafts.svelte'
	import { capabilitiesInWorkspace } from '$lib/operatorWriteRights'
	import type {
		RawAppRuntimeLogRequester,
		RawAppRunsProvider,
		RawAppScreenshotRequester
	} from '$lib/components/raw_apps/utils'
	import type { RawAppDomRequester } from '$lib/components/raw_apps/rawAppDom'
	import type { InspectorElementInfo } from '$lib/components/copilot/chat/app/core'
	import { useLocalStorageValue } from '$lib/svelte5Utils.svelte'
	import AppRenderTrustGate from '$lib/components/apps/AppRenderTrustGate.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { createAsyncConfirmationModal } from '$lib/components/common/confirmationModal/asyncConfirmationModal.svelte'
	import type { Runnable } from '$lib/components/raw_apps/rawAppPolicy'

	let {
		runtime,
		path,
		workspaceId,
		onNavigate,
		isActiveSession = true,
		active = true,
		newRawApp = false,
		fullscreen = false
	}: {
		runtime: SessionRuntime
		path: string
		workspaceId: string
		onNavigate?: (item: WorkspaceItem) => void
		/** Forwarded to SessionEditorTarget — only the visible session claims the
		 * workspace's single live-editor slot. */
		isActiveSession?: boolean
		/** Whether this is the visible preview tab (forwarded as isActiveTab). */
		active?: boolean
		/** The tab was opened on an app the new-app builder just started. */
		newRawApp?: boolean
		/** Preview panel is in full screen. */
		fullscreen?: boolean
	} = $props()

	// The side panel leaves little room for the file sidebar, full screen leaves plenty:
	// each keeps its own sidebar and split preferences, the sidebar open by default only
	// in full screen.
	const panelSidebarCollapsed = useLocalStorageValue(
		'raw-app-sidebar-collapsed-preview',
		true,
		'boolean'
	)
	const fullscreenSidebarCollapsed = useLocalStorageValue(
		'raw-app-sidebar-collapsed-preview-fullscreen',
		false,
		'boolean'
	)
	const panelSplitWithPreview = useLocalStorageValue(
		'raw-app-split-with-preview-preview',
		false,
		'boolean'
	)
	const fullscreenSplitWithPreview = useLocalStorageValue(
		'raw-app-split-with-preview-preview-fullscreen',
		false,
		'boolean'
	)

	// This tab's own raw-app cell; each open app editor binds its own store.
	const cell = $derived(runtime.rawAppCell(path))

	// New only while it is still the untouched template: once built on, telling the chat it
	// is a fresh app would steer it away from the work already there.
	const untouchedTemplate = $derived.by(() => {
		const files = cell.store.val?.files
		if (!newRawApp || (cell.saved.val && !cell.saved.val.no_deployed) || !files) return false
		const count = Object.keys(files).length
		return [
			...Object.values(FRAMEWORK_TEMPLATES),
			...Object.values(BUILDER_FRAMEWORK_TEMPLATES)
		].some((template: Record<string, string>) => {
			const keys = Object.keys(template)
			return count === keys.length && keys.every((k) => files[k] === template[k])
		})
	})
	let diffDrawer: DiffDrawer | undefined = $state()

	// A new app arrives here before anything is saved, on the starter template: its setup
	// is asked over the session it will be built in. Once saved it has been set up, which
	// is also what a reload sees.
	let setupSettled = $state(false)
	const awaitingSetup = $derived(
		newRawApp &&
			!setupSettled &&
			// Held until the first send, it was set up before this view remounted.
			!runtime.holdsDraft(workspaceId, 'raw_app', path) &&
			isActiveSession &&
			active &&
			cell.slot.loadedPath === path &&
			!!cell.store.val &&
			!cell.saved.val
	)

	async function onSetup(result: RawAppTemplatePickerResult, mode: RawAppBuildMode) {
		setupSettled = true
		const val = cell.store.val
		if (!val) return
		const setUp = {
			...val,
			files: { ...result.files },
			runnables: {
				...result.runnables,
				...(capabilitiesInWorkspace(workspaceId).apps === 'compose'
					? {}
					: structuredClone(STARTER_RUNNABLES))
			},
			data: result.data,
			policy: result.policy
		}
		if (mode === 'ai') {
			// The session's first send saves it; until then it lives in this tab only.
			runtime.holdDraftUntilSend(workspaceId, 'raw_app', path)
			cell.store.val = setUp
			// Written now rather than on the autosave debounce: the reload below reads it back.
			UserDraft.save('raw_app', path, runtimeRawAppToDraft(setUp), { workspace: workspaceId })
			// Remounts the editor so the preview builds the picked template.
			await runtime.loadRawApp(workspaceId, path, true)
			return
		}
		// Saved directly: the editor page reads it back by path. Through this tab's store it would
		// reach the editor mounted under the picker, which resets `data` to its own data table policy.
		const key = { workspace: workspaceId, itemKind: 'raw_app' as const, path }
		await UserDraftDbSyncer.save({ ...key, value: runtimeRawAppToDraft(setUp), immediate: true })
		const saved = UserDraftDbSyncer.getState(key)
		if (saved.state === 'failed') {
			sendUserToast(`Could not save the app: ${saved.failureMessage ?? 'unknown error'}`, true)
			// Left parked, the syncer would retry this setup on unmount or page close, after the
			// user may have dismissed the reopened picker or chosen to build with AI instead.
			UserDraftDbSyncer.dropPending(key)
			setupSettled = false
			return
		}
		// The session was opened for this app alone; with nothing said in it, it goes.
		const unused = runtime.manager.displayMessages.length === 0
		await goto(withWorkspaceParam(`/apps_raw/edit/${path}`, workspaceId))
		if (unused) removeSession(runtime.sessionId)
	}

	// Path typed in the editor header, surfaced when it differs from the stored
	// path. Mirror it into the runtime draft as `draft_path` so the rename
	// mutates this cell's store → the autosave sig changes → the draft is saved
	// (and the home/review/Drafts lists show the friendly name). Mirrors the
	// full-page /apps_raw/edit route.
	let pendingDraftPath = $state<string | undefined>(undefined)
	// The header collapses both "not yet bound" and "reverted to baseline" to
	// `undefined`. `surfacedDraftPath` tells them apart: the initial undefined
	// (before the header binds) must not clobber the `draft_path` seeded by
	// loadRawApp, but a revert/clear after a real typed path must drop the stale
	// friendly name — mirroring the script codec's `else delete draft_path`.
	let surfacedDraftPath = false
	$effect(() => {
		const dp = pendingDraftPath
		untrack(() => {
			const val = cell.store.val
			if (!val) return
			if (dp !== undefined) {
				surfacedDraftPath = true
				if (val.draft_path !== dp) val.draft_path = dp
			} else if (
				surfacedDraftPath &&
				val.draft_path !== undefined &&
				// Equal to the saved path, it is not stale: a deploy just moved the app
				// there. Clearing it would schedule a save of this cell at the old path
				// that lands after the deploy discarded it, and the moved draft row
				// would come back on the new path.
				val.draft_path !== cell.saved.val?.path
			) {
				val.draft_path = undefined
			}
		})
	})

	function openFork(forkPath: string) {
		runtime.previewTabs.open({
			type: 'item',
			item: { kind: 'app', raw_app: true, path: forkPath, summary: '' }
		})
	}

	async function reloadDeployed() {
		await runtime.loadRawApp(workspaceId, path, true, true)
	}

	async function restoreDeployed() {
		diffDrawer?.closeDrawer()
		await runResetToDeployed({
			workspace: workspaceId,
			itemKind: 'raw_app',
			path,
			onResetToDeployed: reloadDeployed
		})
		invalidateWorkspaceDrafts(workspaceId)
	}

	let runtimeLogRequester = $state<RawAppRuntimeLogRequester | undefined>(undefined)
	function registerRuntimeLogRequester(requester: RawAppRuntimeLogRequester | undefined) {
		runtimeLogRequester = requester
	}
	$effect(() => {
		const p = path
		const r = runtimeLogRequester
		if (!r) return
		runtime.registerRuntimeLogRequester(p, r)
		return () => runtime.unregisterRuntimeLogRequester(p, r)
	})

	function registerRunsProvider(provider: RawAppRunsProvider | undefined) {
		runtime.setAppRunsProvider(provider)
	}

	// This tab's live DOM query requester, registered in the runtime's per-app-path
	// map below so search_dom / read_dom can reach it while it is mounted.
	let domRequester = $state<RawAppDomRequester | undefined>(undefined)
	function registerDomRequester(requester: RawAppDomRequester | undefined) {
		domRequester = requester
	}
	// Register this tab's requester keyed by its app path. ALL mounted preview
	// tabs register (hidden ones stay mounted), so a DOM-scoped turn reads its own
	// app's live DOM even when another tab is visible — search_dom / read_dom route
	// by the chip's app path.
	$effect(() => {
		const p = path
		const r = domRequester
		if (!r) return
		runtime.registerDomRequester(p, r)
		return () => runtime.unregisterDomRequester(p, r)
	})
	// The visible tab is the default target for a query that names no app path.
	const domSlotOwner = {}
	$effect(() => {
		if (!active) return
		runtime.setActiveDomApp(path, domSlotOwner)
		return () => runtime.releaseActiveDomApp(domSlotOwner)
	})

	// An element picked in the preview inspector becomes a selector chip on the
	// session chat (the model reads it live via search_dom / read_dom). Target
	// this session's own manager (runtime.manager) — NOT the global singleton;
	// the session chat is driven by the per-session AIChatManager.
	function onInspectorSelect(info: InspectorElementInfo, additive: boolean) {
		const el = {
			selector: info.path,
			// Scope the chip to THIS app: a selector only resolves against the app it
			// was picked from, and a session can have several raw-app preview tabs.
			appPath: path,
			tagName: info.tagName,
			id: info.id,
			className: info.className
		}
		// Shift-click adds to the selection; a plain click replaces it (single-select).
		if (additive) runtime.manager.contextManager.addSelectedDomElement(el)
		else runtime.manager.contextManager.setSelectedDomElement(el)
	}

	// The chip list is the source of truth for the preview's highlights: push the
	// current selectors down so the preview renders one highlight per chip. Only
	// this app's chips (a foreign chip would resolve against the wrong preview).
	const selectedDomSelectors = $derived(
		runtime.manager.contextManager
			.getSelectedContext()
			.filter((c) => c.type === 'app_dom_selector')
			.filter((c) => c.appPath === path)
			.map((c) => c.selector)
	)

	// Chips route per app (each carries its app path) and highlights are filtered
	// per app, so cross-app chips are technically safe. But the composer chip row
	// shows every chip without an app label, so chips from two apps would be
	// indistinguishable there. Keep the selection to a single app: when this tab
	// becomes active, drop any chips belonging to a different app.
	$effect(() => {
		if (!active) return
		const p = path
		untrack(() => {
			const foreign = runtime.manager.contextManager
				.getSelectedContext()
				.some((c) => c.type === 'app_dom_selector' && c.appPath !== p)
			if (foreign) runtime.manager.contextManager.clearSelectedDomElements()
		})
	})

	// Removals originating in the preview (× on an overlay) or on rebuild. Scope to
	// this app: another preview tab can hold a chip with the same selector string.
	function onInspectorDeselect(selector: string) {
		runtime.manager.contextManager.removeSelectedDomElement(selector, path)
	}
	// Fired when this preview clears its inspector (toggle off, or a rebuild emits
	// inspectorClear). Scope to this app: every mounted preview rebuilds
	// independently, so an unscoped clear would wipe a selection made in another.
	function onInspectorClearAll() {
		runtime.manager.contextManager.clearSelectedDomElements(path)
	}

	// The inline mini-composer sits over ONE element: with several selected, the model could not
	// tell which one the prompt is about. Match appPath too, as selectors are generated per app
	// and collide across them.
	function onInlinePrompt(selector: string, prompt: string) {
		const { contextManager } = runtime.manager
		const picks = contextManager
			.getSelectedContext()
			.filter((c) => c.type === 'app_dom_selector')
			.filter((c) => c.selector === selector && c.appPath === path)
		contextManager.removeSelectedDomElement(selector, path)
		runtime.manager.sendOrQueue(prompt, picks)
	}

	// The preview host keeps every opened tab mounted, so registering on mount would
	// leave a background tab owning the runtime's single screenshot slot and
	// take_screenshot would capture an app the user isn't looking at. Ownership
	// follows the visible tab instead, and only the owner may release it.
	let screenshotRequester = $state<RawAppScreenshotRequester | undefined>(undefined)
	function registerScreenshotRequester(requester: RawAppScreenshotRequester | undefined) {
		screenshotRequester = requester
	}
	$effect(() => {
		const requester = screenshotRequester
		if (!active || !requester) return
		runtime.setScreenshotRequester(requester)
		return () => runtime.clearScreenshotRequester(requester)
	})

	// The draft's inline code may come straight from the model, so the preview starts it as a
	// job only as test_run_app_runnable would: once the user confirms that code, unless the
	// session's posture accepts that tool's confirmations.
	const confirmRunModal = createAsyncConfirmationModal()
	const confirmedInlineCode = new Map<string, string>()
	let pendingConfirmation: Promise<unknown> = Promise.resolve()
	function confirmInlineRun(key: string, runnable: Runnable): Promise<boolean> {
		if (runtime.manager.shouldAutoAcceptTool('test_run_app_runnable')) return Promise.resolve(true)
		const inline = runnable && 'inlineScript' in runnable ? runnable.inlineScript : undefined
		const code = JSON.stringify([inline?.language, inline?.content])
		const asked = pendingConfirmation.then(async () => {
			if (confirmedInlineCode.get(key) === code) return true
			const confirmed = await confirmRunModal.ask({
				title: `Run the backend runnable "${key}" of ${path}?`,
				confirmationText: 'Run',
				type: 'info',
				alwaysPortal: true,
				children:
					'<p>The preview asks to run this runnable as its draft code stands, which may have been written in this session. It runs with your permissions.</p>'
			})
			if (confirmed) confirmedInlineCode.set(key, code)
			return confirmed
		})
		pendingConfirmation = asked.catch(() => {})
		return asked
	}
</script>

{#if cell.saved.val}
	<DiffDrawer bind:this={diffDrawer} {restoreDeployed} aiChat={runtime.manager} />
{/if}
<ConfirmationModal {...confirmRunModal.props} />
<SessionEditorTarget
	{runtime}
	kind="raw_app"
	{path}
	{workspaceId}
	{onNavigate}
	{isActiveSession}
	isActiveTab={active}
	{newRawApp}
	isNew={() => untouchedTemplate}
	effectivePath={() =>
		// A raw app's typed rename lives in `draft_path` (`val.path` is the storage
		// key), unlike scripts where `val.path` is the typed name — without it the
		// live-draft registration hides a staged rename from lists and pickers.
		(cell.store.val?.draft_path || cell.store.val?.path) ?? path}
>
	{#snippet editor()}
		<!-- Over the whole page, not the preview pane: it decides what the session is for. -->
		<ViewportOverlays>
			<RawAppTemplatePicker
				bind:open={() => awaitingSetup, (open) => (setupSettled = !open)}
				onStart={onSetup}
			/>
		</ViewportOverlays>
		{#key `${workspaceId}/${path}`}
			{#if cell.store.val}
				<!-- Asked once the content is here, about the deployed version it came with. -->
				<AppRenderTrustGate
					workspace={workspaceId}
					{path}
					version={cell.saved.val?.deployed_version}
					inline="isolate"
				>
					{#snippet children(gate)}
						{#if cell.store.val}
							<!-- newApp: a draft-only app (no_deployed=true) has a truthy synthesized
			     savedApp but no deployed row, so it must deploy via createApp — keying
			     on !savedApp alone would updateApp a never-deployed path and 404
			     "not found". -->
							<!-- These bind: targets live on this tab's editor cell (cell.store.val /
			     cell.saved.val), reactive state owned by the SessionRuntime class (via
			     rawAppCell), not by a component ancestor — so Svelte's ownership check
			     flags a false positive here. -->
							<!-- version / draftBaseVersion: the pair the session's draft carries, so the
			     deploy guard and the drawer compare what the full-page editor does;
			     without them every deploy from a session tab reads as up to date. -->
							<!-- svelte-ignore ownership_invalid_binding -->
							<RawAppEditor
								bind:files={cell.store.val.files}
								bind:runnables={cell.store.val.runnables}
								bind:data={cell.store.val.data}
								bind:summary={cell.store.val.summary}
								bind:pendingDraftPath
								bind:pendingDraftSettings={
									() => undefined,
									(s: { labels: string[]; icon: AppIcon | null } | undefined) => {
										// The header reports its settings on mount too: only a change reaches the draft.
										const v = cell.store.val
										if (!s || !v) return
										if ((v.labels ?? []).join('\n') !== s.labels.join('\n')) v.labels = s.labels
										if (!sameAppIcon(v.icon ?? undefined, s.icon ?? undefined)) v.icon = s.icon
									}
								}
								labels={cell.store.val.labels}
								icon={cell.store.val.icon ?? undefined}
								newPath={cell.store.val.draft_path ?? cell.store.val.path}
								{path}
								autosaveWorkspace={workspaceId}
								autosavePath={path}
								bind:policy={cell.store.val.policy}
								bind:savedApp={cell.saved.val}
								version={cell.store.val?.parent_version ?? cell.saved.val?.deployed_version}
								draftBaseVersion={cell.store.val?.parent_version != null
									? String(cell.store.val.parent_version)
									: undefined}
								newApp={!cell.saved.val || cell.saved.val.no_deployed === true}
								{diffDrawer}
								{onNavigate}
								onOpenFork={openFork}
								condensedHeader={true}
								onResetToDeployed={reloadDeployed}
								onDeploy={(e) => runtime.itemDeployed(workspaceId, 'raw_app', path, e.path)}
								sidebarCollapsedState={fullscreen
									? fullscreenSidebarCollapsed
									: panelSidebarCollapsed}
								splitWithPreviewState={fullscreen
									? fullscreenSplitWithPreview
									: panelSplitWithPreview}
								defaultSplitWithPreview={false}
								onRuntimeLogRequester={registerRuntimeLogRequester}
								onRunsProvider={registerRunsProvider}
								onDomRequester={registerDomRequester}
								{onInspectorSelect}
								{selectedDomSelectors}
								{onInspectorDeselect}
								{onInspectorClearAll}
								{onInlinePrompt}
								onScreenshotRequester={registerScreenshotRequester}
								forceSandbox
								confirmInlineRun={(key, runnable) =>
									gate
										.confirmInlineRun(key, runnable)
										.then((ok) => ok && confirmInlineRun(key, runnable))}
							/>
						{/if}
					{/snippet}
				</AppRenderTrustGate>
			{/if}
		{/key}
	{/snippet}
</SessionEditorTarget>
