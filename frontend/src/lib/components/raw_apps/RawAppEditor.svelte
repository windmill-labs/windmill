<script lang="ts">
	import HostWindow from '$lib/components/common/HostWindow.svelte'
	import { overlayHostActive } from '$lib/components/common/overlayHost.svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import { paneMinPercent } from '$lib/utils/splitpaneSizing'
	import RawAppInlineScriptsPanel from './RawAppInlineScriptsPanel.svelte'
	import type { JobById } from '../apps/types'
	import type { AppIcon } from '../apps/appIcon'
	import RawAppEditorHeader from './RawAppEditorHeader.svelte'
	import RawAppYamlEditor, { type RawAppYamlUpdate } from './RawAppYamlEditor.svelte'
	import type Drawer from '../common/drawer/Drawer.svelte'
	import Alert from '../common/alert/Alert.svelte'
	import { Button } from '../common'
	import { AppService, type Policy, WorkspaceService } from '$lib/gen'
	import DiffDrawer from '../DiffDrawer.svelte'
	import { deepEqual } from 'fast-equals'

	// import { addWmillClient } from './utils'
	import RawAppBackgroundRunner from './RawAppBackgroundRunner.svelte'
	import { setOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useLocalStorageValue } from '$lib/svelte5Utils.svelte'
	import {
		WMILL_TS_PATH,
		genWmillTs,
		normalizeRawAppRuntimeLogs,
		createRawAppBuildTracker,
		RAW_APP_BUILD_WAIT_MS,
		type Runnable,
		type RawAppRuntimeLogEntry,
		type RawAppRuntimeLogRequester,
		type RawAppRunSummary,
		type RawAppRunsProvider,
		type RawAppScreenshotRequester,
		type LayoutFlag,
		RAW_APP_SANDBOX_FLAGS,
		RAW_APP_PREVIEW_RELAY,
		rawAppStorageKey,
		rawAppCtx,
		readRawAppStorage,
		applyRawAppStorageOp,
		uiBuilderFiles,
		filesFromUiBuilder,
		UNPARSED_CONFIG_NOTICE,
		type EditorConfigMemory
	} from './utils'
	import { runDomQueryOnHtml, type RawAppDomQuery, type RawAppDomRequester } from './rawAppDom'
	import InlinePrompt from '../copilot/chat/InlinePrompt.svelte'
	import DarkModeObserver from '../DarkModeObserver.svelte'
	import { getAppliedDarkModeVariant, type DarkModeVariant } from '$lib/darkModeVariant'
	import RawAppSidebar from './RawAppSidebar.svelte'
	import type { Modules } from './RawAppModules.svelte'
	import { isRunnableByName, isRunnableByPath, type PathRunType } from '../apps/inputType'
	import { aiChatManager, AIMode } from '../copilot/chat/AIChatManager.svelte'
	import { getContext, onMount, onDestroy, untrack } from 'svelte'
	import { registerPendingEditor } from '../pendingEditorFlush'
	import type {
		AppDatatableMetadata,
		LintResult,
		InspectorElementInfo
	} from '../copilot/chat/app/core'
	import {
		createAppDomSelectorElement,
		createAppSelectedContext,
		type AppCodeSelectionElement
	} from '../copilot/chat/context'
	import { CAPTURE_FIT, MAX_IMAGE_EDGE } from '../copilot/chat/imageUtils'
	import { rawAppLintStore } from './lintStore'
	import { dbSchemas, userStore } from '$lib/stores'
	import { getAiChatManager } from '$lib/components/copilot/chat/aiChatManagerContext'
	import { bundleRawAppDraft } from '$lib/components/copilot/chat/global/rawAppBundlerBridge'
	import { useActingUser } from '$lib/actingUser.svelte'
	import { appPreviewOnBehalfOf } from '$lib/utils/previewOnBehalfOf'
	import RawAppSdkConsent from './RawAppSdkConsent.svelte'
	import {
		hasStoredSdkConsent,
		movePreviewSdkConsent,
		sdkConsentCovers,
		storeSdkConsent
	} from './sdkScopes'
	import {
		MousePointerSquareDashed,
		RefreshCw,
		Columns2,
		ChevronDown,
		Eye,
		SquareArrowOutUpRight
	} from 'lucide-svelte'
	import DraggableTabs, { type TabItem } from '$lib/components/common/tabs/DraggableTabs.svelte'
	import { runScriptAndPollResult } from '../jobs/utils'
	import { writingJobOptions } from '../jobs/writingJob'
	import { RawAppHistoryManager } from './RawAppHistoryManager.svelte'
	import { sendUserToast } from '$lib/utils'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { UserDraft } from '$lib/userDraft.svelte'
	import { assertDraftSaved } from '$lib/components/sessions/pageDrawerSession'
	import { setOpenInSessionHandoff } from '$lib/components/sessions/openInSessionContext'
	import { openSourceInSession } from '$lib/components/sessions/sessionSwitch.svelte'
	import {
		buildDataTableWhitelist,
		parseDataTableRef,
		formatDataTableRef,
		isDatatableTableAllowed,
		type RawAppData,
		DEFAULT_DATA,
		appDatatableRole,
		extractDataConfig
	} from './dataTableRefUtils'
	import { datatableReference } from '../dbTypes'
	import { randomSecret, randomUUID } from '$lib/utils/uuid'
	import { editorFontSize } from '$lib/editorFontSize.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { conformBuilderAppPolicy } from './builderAppPolicy'
	import { parseInspectorElement } from './rawAppInspector'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()

	interface Props {
		files?: Record<string, string>
		runnables?: Record<string, Runnable>
		/** Data configuration including tables and creation policy */
		data?: RawAppData
		newApp: boolean
		policy: Policy
		summary?: string
		path: string
		newPath?: string | undefined
		/** Initial labels for the app, threaded from the loaded app data. */
		labels?: string[]
		/** Initial icon, threaded like `labels`. */
		icon?: AppIcon
		savedApp?:
			| {
					value: any
					draft?: any
					path: string
					summary: string
					policy: any
					draft_only?: boolean
					/** No deployed counterpart exists (draft-only); disables Diff. */
					no_deployed?: boolean
					custom_path?: string
					labels?: string[]
					icon?: AppIcon
			  }
			| undefined
		diffDrawer?: DiffDrawer | undefined
		onNavigate?: (item: import('$lib/components/workspacePicker').WorkspaceItem) => void
		/** Fired after a successful deploy; the session preview reloads on it and the route
		 *  re-pins the draft's fork base. `version` is what this deploy wrote and `head`
		 *  what is deployed now: the two differ when another deploy landed beside it. */
		onDeploy?: (e: {
			path: string
			version?: number
			head?: number
			headBy?: string
			headAt?: string
		}) => void
		/** Collapsed state of the file/runnable sidebar, for a context that keeps its
		 * own preference; the editor follows it live when the caller swaps it and
		 * never collapses it on a narrow open. Defaults to the full-page editor's
		 * persisted preference. */
		sidebarCollapsedState?: LayoutFlag
		/** "Split with Preview" state, likewise owned by the caller and followed live.
		 * Takes precedence over `defaultSplitWithPreview` and `compact`. */
		splitWithPreviewState?: LayoutFlag
		liveEditorDraftStoragePath?: string
		/** Indicator-only overrides forwarded to RawAppEditorHeader so the
		 *  sessions preview's AutosaveIndicator watches the session's
		 *  (workspace, path). Undefined on the full-page editor. */
		autosaveWorkspace?: string
		autosavePath?: string
		/** Initial value for the "Split with Preview" tab-bar toggle. Defaults
		 * to `true` (split mode, preview always pinned to the right). Set
		 * `false` when the editor mounts inside a context that wants single-
		 * view by default with the Preview tab selected — e.g. session
		 * previews, where the editor pane is already narrow. The user can
		 * still toggle the mode after mount; this prop only seeds the
		 * initial state. */
		defaultSplitWithPreview?: boolean
		/** Open on the preview alone, with the file sidebar and the build logs retracted,
		 * whatever the width, as a narrow container does. The saved sidebar preference is
		 * left as it is. */
		compact?: boolean
		/** User-typed path when it differs from `savedApp.path`. The route injects
		 *  it as `draft_path` so the home row shows the friendly name, not `draft_{uuid}`. */
		pendingDraftPath?: string | undefined
		/** The labels and icon being edited, for the route's autosaved draft. */
		pendingDraftSettings?: { labels: string[]; icon: AppIcon | null } | undefined
		// Threaded to the AutosaveIndicator's "Reset to deployed" button.
		/** `Exit & see details`: see RawAppEditorHeader. */
		onDetails?: (e: { path: string }) => void
		/** See RawAppEditorHeader. */
		detailsHref?: (path: string) => string
		/** See RawAppEditorHeader. */
		onOpenFork?: (path: string) => void
		onResetToDeployed?: () => void | Promise<void>
		/** The app_version the draft forked from, for the deploy-time "new version
		 *  deployed" guard: deploying is refused with a confirmation while it is not
		 *  the head. The head at load when the draft's base is unknown; undefined for
		 *  a draft-only app. */
		version?: number | undefined
		/** Moves the draft's base to the deployed head and keeps its content;
		 *  offered in the diff drawer while the draft is behind. */
		onTakeLatest?: (head?: string) => void | Promise<void>
		/** The app_version the draft forked from, threaded to the topbar's diff drawer. */
		draftBaseVersion?: string | undefined
		// See ScriptBuilderProps — same indicator semantics.
		loadedFromDraft?: boolean
		othersDraftsCount?: number
		onOpenOthersDrafts?: () => void
		onRuntimeLogRequester?: (requester: RawAppRuntimeLogRequester | undefined) => void
		onRunsProvider?: (provider: RawAppRunsProvider | undefined) => void
		// Session preview only: expose a live DOM query requester (search/read the
		// rendered preview by CSS selector) and forward inspector element picks so
		// they can be attached to the session chat as selector context chips.
		onDomRequester?: (requester: RawAppDomRequester | undefined) => void
		// `additive` (Shift held) adds to the selection; otherwise it replaces it.
		onInspectorSelect?: (info: InspectorElementInfo, additive: boolean) => void
		// Session preview only: the chat's current DOM-selector chips (source of
		// truth). Pushed into the preview so it renders one highlight per selector.
		selectedDomSelectors?: string[]
		onInspectorDeselect?: (selector: string) => void
		onInspectorClearAll?: () => void
		// Session preview only: send a prompt scoped to a selected element (via the
		// inline mini-composer anchored over it in the preview).
		onInlinePrompt?: (selector: string, prompt: string) => void
		onScreenshotRequester?: (requester: RawAppScreenshotRequester | undefined) => void
		// Restoring an older deployment from the history drawer. A callback prop
		// (not `on:restore` forwarding): forwarding a `createEventDispatcher`
		// event up through these runes-mode components silently drops it.
		onRestore?: (restoredApp: any, version?: number) => void
		// Deploy created the app at a new path; the page navigates to it. Callback
		// prop for the same reason as `onRestore` — `on:savedNewAppPath` forwarding
		// through these runes-mode components is dropped.
		onSavedNewAppPath?: (path: string) => void
		// Condensed top bar: smaller (sm) buttons, a shorter bar, and the
		// EditorHeader's path/breadcrumb row dropped (summary only). Used by the
		// session preview to save vertical room.
		condensedHeader?: boolean
		/** True for the route's own editor: its top bar becomes the page header. */
		ownsPageHeader?: boolean
		/** Previews in the opaque shell whatever the app's `policy.sandbox` says. */
		forceSandbox?: boolean
		/** Awaited before the preview starts a backend run as the editor's user. */
		waitToRun?: () => Promise<void>
	}

	let {
		files = $bindable({}),
		runnables = $bindable({}),
		data = $bindable(DEFAULT_DATA),
		newApp,
		policy = $bindable(),
		summary = $bindable(''),
		path,
		newPath = undefined,
		labels = undefined,
		icon = undefined,
		savedApp = $bindable(undefined),
		diffDrawer = undefined,
		onNavigate,
		onDeploy = undefined,
		sidebarCollapsedState = undefined,
		splitWithPreviewState = undefined,
		liveEditorDraftStoragePath = undefined,
		autosaveWorkspace = undefined,
		autosavePath = undefined,
		defaultSplitWithPreview = true,
		compact = false,
		pendingDraftPath = $bindable(undefined),
		pendingDraftSettings = $bindable(),
		onDetails,
		detailsHref,
		onOpenFork,
		onResetToDeployed,
		loadedFromDraft = false,
		othersDraftsCount = 0,
		onOpenOthersDrafts,
		onRuntimeLogRequester = undefined,
		onRunsProvider = undefined,
		onDomRequester = undefined,
		onInspectorSelect = undefined,
		selectedDomSelectors = [],
		onInspectorDeselect = undefined,
		onInspectorClearAll = undefined,
		onInlinePrompt = undefined,
		onScreenshotRequester = undefined,
		onRestore,
		onSavedNewAppPath,
		forceSandbox = false,
		waitToRun,
		condensedHeader = false,
		ownsPageHeader = false,
		version = undefined,
		onTakeLatest = undefined,
		draftBaseVersion = undefined
	}: Props = $props()

	const aiChat = getAiChatManager()
	const aiInfo = $derived(aiChat.aiInfo)

	// Workspace this editor operates on: the session's acting workspace when
	// embedded in a session preview (autosaveWorkspace), else the navigation
	// workspace. Deploy/save/background-runner must target it, not the navigation one.
	const opWorkspace = $derived(autosaveWorkspace ?? $operatingWorkspace)
	// Everything under the editor acts on it too (see operatingWorkspace.svelte.ts).
	setOperatingWorkspace(() => opWorkspace)
	const operatingUser = useActingUser(() => opWorkspace)
	let previewOnBehalfOf = $derived(appPreviewOnBehalfOf(operatingUser.current, policy))

	// The path autosaves land on, which is what the session preview loads the app by.
	const draftStoragePath = $derived(autosavePath ?? liveEditorDraftStoragePath)

	// Materialize a brand-new app's draft before the session preview loads it by
	// path — an untouched new app never autosaved, so forcePersist is the only
	// thing that creates the row. Gated to never-deployed: forcePersist skips the
	// discardIf baseline, safe only when there is none.
	async function persistDraftForSession(): Promise<void> {
		if (!opWorkspace || draftStoragePath === undefined) return
		const query = { workspace: opWorkspace, itemKind: 'raw_app' as const, path: draftStoragePath }
		await UserDraftDbSyncer.flush(query)
		if (newApp) {
			await UserDraft.forcePersist('raw_app', draftStoragePath, { workspace: opWorkspace })
		}
		assertDraftSaved(query)
	}

	const sessionOpen = $derived(
		path
			? {
					target: { kind: 'raw_app' as const, path },
					workspaceId: opWorkspace ?? undefined,
					beforeOpen: persistDraftForSession
				}
			: undefined
	)

	// Reaches the AI entry point in an inline script's toolbar, which sits too deep
	// in the sidebar to be handed a prop. A raw app has no addressable sub-editor,
	// so the preview just opens the app.
	setOpenInSessionHandoff({ source: () => sessionOpen })

	let header: RawAppEditorHeader | undefined = $state(undefined)
	/** The Deployed↔Current diff, for the route's stale-draft prompt. */
	export function openDiffDrawer() {
		return header?.openDiffDrawer()
	}

	// Convert to object format for child components
	let dataTableRefsObjects = $derived(data.tables.map(parseDataTableRef))
	let dataTableWhitelist = $derived(buildDataTableWhitelist(dataTableRefsObjects))

	type DataTableTablesMetadata = {
		datatable_name: string
		schemas: Record<string, string[]>
		error?: string
	}

	function countTables(schemas: Record<string, string[]>): number {
		return Object.values(schemas).reduce((acc, tables) => acc + tables.length, 0)
	}

	function withTableCount(datatable: DataTableTablesMetadata): AppDatatableMetadata {
		return {
			datatable_name: datatable.datatable_name,
			schemas: datatable.schemas,
			tableCount: countTables(datatable.schemas),
			...(datatable.error && { error: datatable.error })
		}
	}

	function isDatatableTableWhitelisted(
		datatableName: string,
		schemaName: string,
		tableName: string
	): boolean {
		return isDatatableTableAllowed(dataTableWhitelist, datatableName, schemaName, tableName)
	}

	function filterDatatableTables(allTables: DataTableTablesMetadata[]): AppDatatableMetadata[] {
		if (dataTableWhitelist.datatables.size === 0) {
			return allTables.map(withTableCount)
		}

		const results: AppDatatableMetadata[] = []
		for (const datatable of allTables) {
			if (!dataTableWhitelist.datatables.has(datatable.datatable_name)) {
				continue
			}

			if (dataTableWhitelist.allTablesDatatables.has(datatable.datatable_name)) {
				results.push(withTableCount(datatable))
				continue
			}

			const allowedTables = dataTableWhitelist.tables.get(datatable.datatable_name)
			if (!allowedTables) {
				results.push(
					withTableCount({
						datatable_name: datatable.datatable_name,
						schemas: {},
						error: datatable.error
					})
				)
				continue
			}

			const filteredSchemas: Record<string, string[]> = {}
			for (const [schemaName, tableNames] of Object.entries(datatable.schemas)) {
				const allowedTablesInSchema = allowedTables.get(schemaName)
				if (!allowedTablesInSchema) continue

				const filteredTables = tableNames.filter((tableName) =>
					allowedTablesInSchema.has(tableName)
				)
				if (filteredTables.length > 0) {
					filteredSchemas[schemaName] = filteredTables
				}
			}

			results.push(
				withTableCount({
					datatable_name: datatable.datatable_name,
					schemas: filteredSchemas,
					error: datatable.error
				})
			)
		}

		return results
	}

	// Initialize history manager
	const historyManager = new RawAppHistoryManager({
		maxEntries: 50,
		autoSnapshotInterval: 5 * 60 * 1000 // 5 minutes
	})
	historyManager.manualSnapshot(files ?? {}, runnables, summary, data)

	let iframe: HTMLIFrameElement | undefined = $state(undefined)
	const PREVIEW_SHELL_URL = '/ui_builder/app-preview.html'
	// The served shell is `CSP: sandbox` (opaque origin). An app without sandbox
	// isolation runs same-origin once deployed, so its preview loads a per-mount
	// blob: copy instead — the same split as `unsandboxedRawAppHtml`, and like it
	// with no `<base>`, so the app resolves URLs as it will once deployed.
	let previewBlobUrl: string | undefined = $state(undefined)
	onMount(() => {
		let url: string | undefined
		let destroyed = false
		fetch(PREVIEW_SHELL_URL)
			.then((res) => {
				if (!res.ok) throw new Error(`${res.status} ${res.statusText}`)
				return res.text()
			})
			.then((html) => {
				if (destroyed) return
				url = URL.createObjectURL(new Blob([html], { type: 'text/html' }))
				previewBlobUrl = url
			})
			.catch((e) => sendUserToast(`Could not load the app preview: ${e}`, true))
		return () => {
			destroyed = true
			if (url) URL.revokeObjectURL(url)
		}
	})
	// The deploy panel cannot switch Viewer mode off, nor drop the identity an app another user
	// deployed carries, so the editor conforms the policy as soon as it opens.
	$effect(() => {
		if ($roleCaps.apps === 'compose' && policy) conformBuilderAppPolicy(policy, $userStore)
	})
	// An app with sandbox isolation previews the way it runs once deployed: in the
	// served, opaque-origin shell, framed with the deployed wrapper's flags. The nonce
	// in its URL only ties a `windmill:ready` to a document that knows that URL: app code
	// in the frame can read it, so it does not tell the shell from the app.
	const sandboxed = $derived(forceSandbox || policy?.sandbox === true)
	const previewStorageKey = $derived(rawAppStorageKey(opWorkspace ?? '', path, true))
	const handshakeNonce = randomSecret()
	const sandboxedShellUrl = `${PREVIEW_SHELL_URL}?wm_hs=${handshakeNonce}`
	const previewShellUrl = $derived(sandboxed ? sandboxedShellUrl : previewBlobUrl)
	// The pop-out of a sandboxed preview: a same-origin page framing the shell. A
	// top-level window can't be sandboxed by its opener, and the opener can't address
	// an opaque-origin window safely. It relays the frame's messages, and their
	// ports, to the editor, and the editor's replies back down. Relayed messages
	// carry our origin, so they travel wrapped: listeners that trust a same-origin
	// message must not see the isolated app's as their own.
	let previewControllerUrl: string | undefined = undefined
	// Editor-to-controller only, never relayed to the app: the consent prompt lives in
	// the editor, so the pop-out says why it is blank.
	const PREVIEW_NOTICE = 'wm:previewNotice'
	onDestroy(() => {
		if (previewControllerUrl) URL.revokeObjectURL(previewControllerUrl)
	})
	function getPreviewControllerUrl(): string {
		previewControllerUrl ??= URL.createObjectURL(
			new Blob(
				[
					`<!DOCTYPE html><html><head><meta charset="utf-8"><title>App preview</title>
<link rel="icon" href="${window.location.origin}/logo.svg">
<style>html,body{margin:0;height:100%}iframe{display:block;border:0;width:100%;height:100%}
#n{position:fixed;inset:0;display:flex;align-items:center;justify-content:center;padding:16px;text-align:center;font:14px system-ui,sans-serif;color-scheme:light dark;background:Canvas;color:CanvasText}#n[hidden]{display:none}</style>
<script>
addEventListener('message', function (e) {
  var frame = document.querySelector('iframe').contentWindow
  if (e.source === frame && opener) opener.postMessage({ type: '${RAW_APP_PREVIEW_RELAY}', data: e.data }, location.origin, e.ports)
  else if (e.source === opener && e.data && e.data.type === '${PREVIEW_NOTICE}') {
    var n = document.getElementById('n')
    n.textContent = e.data.text || ''
    n.hidden = !e.data.text
  } else if (e.source === opener) frame.postMessage(e.data, '*')
})
<\/script></head><body><div id="n" hidden></div><iframe src="${window.location.origin}${sandboxedShellUrl}" sandbox="${RAW_APP_SANDBOX_FLAGS}" allow="clipboard-read; clipboard-write; fullscreen" referrerpolicy="no-referrer"></iframe></body></html>`
				],
				{ type: 'text/html' }
			)
		)
		return previewControllerUrl
	}
	let previewIframe: HTMLIFrameElement | undefined = $state(undefined)
	let previewIframeLoaded = $state(false)
	// The shell answers every build with `inspectorClear`, and the UI Builder
	// rebuilds unchanged code (twice on load). Only a changed build can move what a
	// chip points at, so the clears of the others are skipped: they would drop a
	// chip handed in from the editor before it is sent.
	let previewShellBuild: { css: string; js: string } | undefined = undefined
	let previewClearsToSkip = 0
	// Sandboxed only: the handshake's port. A document the frame is navigated to does
	// not inherit it, but one that sends a fresh `windmill:ready` with the nonce (which
	// app code can read) replaces it, so it carries nothing the preview's app may not see.
	let previewPort: MessagePort | undefined = undefined
	let externalPreviewPort: MessagePort | undefined = undefined
	let lastBuild: { css: string; js: string } | undefined = undefined
	// Detached preview tab/window rendering the same app-preview bundle as the
	// inline pane. Kept live-synced: every build is replayed into it until the
	// user closes it. Not reactive — it's a window handle, not UI state.
	let externalPreviewWindow: Window | null = null
	// Mirrors `previewIframeLoaded` for the detached window: its reload is only
	// initiated, never awaited, so a build posted meanwhile would run in the
	// retiring document and again in its replacement.
	let externalPreviewReady = $state(false)
	let inspectorEnabled = $state(false)
	let bundlerType: 'esbuild' | 'rolldown' = $state('esbuild')
	// rolldown's wasm build uses shared memory, which only exists in a cross-origin
	// isolated document. Windmill never serves the editor isolated, so the switch
	// only shows behind a reverse proxy that adds COOP/COEP to the whole site.
	const rolldownAvailable = globalThis.crossOriginIsolated === true

	// Build/bundler logs forwarded from the UI Builder iframe. We render
	// them as an overlay inside the preview pane (right side) so they're
	// visually tied to the build output, not to the source editor.
	let logs = $state('')

	// Latest UI Builder error; cleared on next successful build.
	let buildError = $state<string | undefined>(undefined)
	const buildTracker = createRawAppBuildTracker()
	// The preview shell can be ready before the UI Builder has the files, so a fresh
	// editor counts as building: reads made then would see an empty page.
	buildTracker.start()
	const BUILD_PENDING_TEXT = `The app is still building (or its build never started, e.g. no index entrypoint file): no build result arrived within ${RAW_APP_BUILD_WAIT_MS / 1000} seconds, so the preview shows an older build or nothing yet. Call get_app_runtime_logs to check the build, then retry.`
	// A failed build never reaches the preview, which keeps the last good one, if any.
	const buildFailedText = (error: string) =>
		`The latest build failed, so the preview does not include the latest edits (it shows the last build that succeeded, or nothing if none has). Fix the build first. Build error:\n${error}`
	const SDK_CONSENT_PENDING_TEXT =
		'The preview is waiting for the user to approve the permissions the app declares in policy.frontend_sdk_scopes, so the app code is not running and the page is empty. This is not a bug in the app: do not change the code. Ask the user to approve the permissions in the preview, then retry.'
	const SDK_STARTING_TEXT =
		'The preview is still loading the permissions the app declares in policy.frontend_sdk_scopes, so the app code has not started yet. Retry in a moment.'
	const VIEWER_PENDING_TEXT =
		'The preview is still looking up the viewer the app receives in window.ctx, so the app code has not started yet. This is not a bug in the app: do not change the code. Retry in a moment.'
	const PREVIEW_SETTLE_MS = 1000
	let editorDestroyed = false
	// Latest uncaught runtime error thrown by the rendered app; cleared on next build.
	let runtimeError = $state<string | undefined>(undefined)
	// Set when a build ran cleanly but never mounted anything into #root — the
	// entrypoint defines a component without ever mounting it. Cleared on next build.
	let emptyRender = $state(false)
	// The repair hint above has to match the app's framework: only React apps have
	// an `index.tsx` and `createRoot`; Svelte mounts from `index.ts`. Keyed
	// off file extensions rather than exact template filenames, which users rename.
	let mountHint = $derived.by(() => {
		const paths = Object.keys(files ?? {}).map((p) => p.replace(/^\//, ''))
		const entrypoint = paths.find((p) => /^index\.(tsx|jsx|ts|js)$/.test(p))
		if (paths.some((p) => p.endsWith('.svelte'))) {
			return {
				entrypoint: entrypoint ?? 'index.ts',
				call: "mount(App, { target: document.getElementById('root')! })"
			}
		}
		return {
			entrypoint: entrypoint ?? 'index.tsx',
			call: "createRoot(document.getElementById('root')!).render(<App />)"
		}
	})
	// Folded when the editor opens on the preview alone, where the log matters only on a
	// failed build (the Preview tab turns red then); shown beside the code in split view.
	let logsCollapsed = $state(untrack(() => !defaultSplitWithPreview || compact))
	let logsDiv: HTMLDivElement | undefined = $state(undefined)
	$effect(() => {
		if (logsDiv && logs && !logsCollapsed) {
			const t = setTimeout(() => logsDiv?.scrollTo(0, logsDiv.scrollHeight), 50)
			return () => clearTimeout(t)
		}
	})

	// Tab system — the source side of the editor area. The sidebar stays the
	// primary navigation; tabs are a secondary surface that's useful when the
	// sidebar is collapsed and on narrow viewports.
	const PREVIEW_TAB_ID = 'preview'
	const FILE_PREFIX = 'file:'
	const RUNNABLE_PREFIX = 'runnable:'
	const previewTab: TabItem = {
		id: PREVIEW_TAB_ID,
		label: 'Preview',
		icon: Eye,
		iconClass: 'text-accent',
		labelClass: 'text-accent',
		closable: false,
		pinned: 'right'
	}
	let tabs: TabItem[] = $state([previewTab])
	let activeTabId: string = $state(PREVIEW_TAB_ID)
	// Seed from the prop, then own the state locally so the user's toggle
	// after mount sticks even if the prop reference changes.
	let ownSplitWithPreview: boolean = $state(untrack(() => defaultSplitWithPreview && !compact))
	const ownSplitState: LayoutFlag = {
		get val() {
			return ownSplitWithPreview
		},
		set val(v) {
			ownSplitWithPreview = v
		}
	}
	const splitState = $derived(splitWithPreviewState ?? ownSplitState)
	const splitWithPreview = $derived(splitState.val)
	const activeTabKind = $derived<'file' | 'runnable' | 'preview'>(
		activeTabId === PREVIEW_TAB_ID
			? 'preview'
			: activeTabId.startsWith(FILE_PREFIX)
				? 'file'
				: 'runnable'
	)
	// Tint the Preview tab red so the error is visible when Preview isn't active.
	function tintPreviewOnError(t: TabItem): TabItem {
		if (t.id !== PREVIEW_TAB_ID || !buildError) return t
		const errClass = 'text-red-600 dark:text-red-400'
		return { ...t, iconClass: errClass, labelClass: errClass }
	}
	const tintTabs = (ts: TabItem[]) => ts.map(tintPreviewOnError)
	// Single mode: both bars mirror the full list (the visible pane carries
	// every tab). Split mode: left = files/runnables, right = Preview only.
	const leftPaneTabs = $derived<TabItem[]>(
		tintTabs(splitWithPreview ? tabs.filter((t) => t.id !== PREVIEW_TAB_ID) : tabs)
	)
	const rightPaneTabs = $derived<TabItem[]>(
		tintTabs(splitWithPreview ? tabs.filter((t) => t.id === PREVIEW_TAB_ID) : tabs)
	)
	// In split mode the right bar always highlights Preview, regardless of the
	// left pane's active file/runnable.
	const rightPaneActiveId = $derived(splitWithPreview ? PREVIEW_TAB_ID : activeTabId)
	const showSource = $derived(activeTabKind === 'file')
	const showRunnable = $derived(activeTabKind === 'runnable')
	// Mount the UI Builder iframe the first time a file is shown (paneA has
	// width then; mounting it at 0-width breaks the VS Code workbench), and
	// keep it mounted so tab switches don't reload it. Mount it as soon as
	// either pane needs it: `showSource` for the source-editor view, OR the
	// preview tab is active — the Preview iframe is fed by `preview`
	// postMessages bundled by the UI Builder iframe, so it needs to be
	// mounted even when the user opens the editor straight on Preview (e.g.
	// session previews seeded with `defaultSplitWithPreview=false`).
	let iframeShouldMount = $state(false)
	$effect(() => {
		if (showSource || activeTabKind === 'preview') iframeShouldMount = true
	})
	// Width of the editor area (both inner panes). The UI Builder iframe is
	// pre-mounted while it's the inactive tab so the editor is ready instantly;
	// but the VS Code workbench inside crashes if it boots at 0 size. So while
	// inactive we keep the iframe at this real width and hide it with
	// `visibility` instead of collapsing it — Monaco boots correctly and
	// revealing a file is just an unhide (no reload, no relayout, no latency).
	let editorAreaWidth = $state(0)

	// Inner pane sizes are a pure function of mode + active tab → derived.
	// `paneARatio` is the user's last manual split drag (set by rememberPaneDrag).
	let paneARatio = $state(50)
	const paneALeftSize = $derived(
		splitWithPreview && activeTabKind !== 'preview'
			? paneARatio
			: activeTabKind === 'preview'
				? 0
				: 100
	)
	const paneBRightSize = $derived(100 - paneALeftSize)
	// Keep a manual drag only when it's a genuine in-between split (0/100 are
	// the programmatic collapsed/full states, not user intent).
	function rememberPaneDrag(v: number) {
		if (splitWithPreview && activeTabKind !== 'preview' && v > 0 && v < 100) {
			paneARatio = v
		}
	}

	function fileTabId(filePath: string) {
		return FILE_PREFIX + filePath
	}
	function runnableTabId(key: string) {
		return RUNNABLE_PREFIX + key
	}
	function fileBaseName(filePath: string) {
		return filePath.split('/').pop() || filePath
	}

	// Default file to open on load: prefer App.*, then index.*, then any source file.
	function pickDefaultFile(f: Record<string, string> | undefined): string | undefined {
		if (!f) return undefined
		const keys = Object.keys(f).filter((p) => !p.endsWith('/'))
		if (keys.length === 0) return undefined
		const isSource = (p: string) =>
			/\.(tsx|jsx|ts|js|svelte|vue)$/i.test(p) && !/package(-lock)?\.json$/i.test(p)
		return (
			keys.find((p) => /(^|\/)App\.(tsx|jsx|ts|js|svelte|vue)$/i.test(p)) ??
			keys.find((p) => /(^|\/)index\.(tsx|jsx|ts|js)$/i.test(p)) ??
			keys.find(isSource) ??
			keys[0]
		)
	}

	// What the editor area shows. Every selection is something it can display, so
	// each one has a tab.
	type EditorSelection =
		| { kind: 'file'; path: string }
		| { kind: 'runnable'; key: string }
		| { kind: 'preview' }

	function selectionOfTab(id: string): EditorSelection {
		if (id.startsWith(FILE_PREFIX)) return { kind: 'file', path: id.slice(FILE_PREFIX.length) }
		if (id.startsWith(RUNNABLE_PREFIX))
			return { kind: 'runnable', key: id.slice(RUNNABLE_PREFIX.length) }
		return { kind: 'preview' }
	}

	// The only writer of `activeTabId`, `selectedRunnable` and `selectedDocument`.
	// Everything switches through here, so the three can't disagree: one left
	// stale marks two sidebar rows selected, or leaves a tab over an empty pane.
	function select(
		next: EditorSelection,
		opts?: { force?: boolean; notifyIframe?: boolean; focus?: boolean }
	): void {
		if (next.kind === 'preview') {
			// In split mode Preview is always shown on the right, so selecting it is
			// a no-op (would collapse the left pane). `force` lets closeTab fall back
			// to it.
			if (!opts?.force && splitWithPreview) return
			activeTabId = PREVIEW_TAB_ID
			selectedRunnable = undefined
			selectedDocument = undefined
			iframeFocusPending = undefined
			return
		}
		if (next.kind === 'file') {
			activeTabId = ensureFileTab(next.path)
			selectedRunnable = undefined
			selectedDocument = next.path
			if (opts?.notifyIframe !== false) openInIframe(next.path, opts?.focus)
			return
		}
		activeTabId = ensureRunnableTab(next.key)
		selectedDocument = undefined
		selectedRunnable = next.key
		iframeFocusPending = undefined
	}

	function activateTab(id: string, opts?: { force?: boolean; focus?: boolean }) {
		if (!tabs.some((t) => t.id === id)) return
		select(selectionOfTab(id), opts)
	}

	// Closing the tab moves the selection off the runnable in the same tick. The
	// stale-tab effect would get there too, but a frame later — long enough for
	// the pane to render "No runnable at id …".
	function deleteRunnable(key: string) {
		delete runnables[key]
		closeTab(runnableTabId(key))
	}

	// Ask the UI Builder iframe to open a document, taking the keyboard only when
	// the user picked it. For a file whose current content the iframe doesn't hold
	// yet, `populateFiles` opens `iframeDocument` in the same message as that
	// content: opening first errors on a new file and races the write on a changed
	// one (the iframe applies the edit twice). It also opens it on iframe load.
	// Documents outside `files` (wmill.ts, ui/, node_modules/) never go through it.
	function openInIframe(path: string, focus = false) {
		iframeDocument = path
		const stored = files?.[path]
		const content = stored === undefined ? undefined : editorFiles({ [path]: stored })[path]
		if (iframeLoaded && (content === undefined || iframeFiles?.[path] === content)) {
			iframeFocusPending = undefined
			iframe?.contentWindow?.postMessage(
				{ type: 'selectFile', path, focus },
				window.location.origin
			)
		} else {
			iframeFocusPending = focus ? path : undefined
		}
	}

	function ensureFileTab(filePath: string): string {
		const id = fileTabId(filePath)
		if (!tabs.some((t) => t.id === id)) {
			// Insert before the pinned preview tab.
			const insertAt = tabs.findIndex((t) => t.pinned === 'right')
			const newTab: TabItem = {
				id,
				label: fileBaseName(filePath),
				closable: true
			}
			tabs = [
				...tabs.slice(0, insertAt === -1 ? tabs.length : insertAt),
				newTab,
				...tabs.slice(insertAt === -1 ? tabs.length : insertAt)
			]
		}
		return id
	}

	function ensureRunnableTab(key: string): string {
		const id = runnableTabId(key)
		if (!tabs.some((t) => t.id === id)) {
			const insertAt = tabs.findIndex((t) => t.pinned === 'right')
			const newTab: TabItem = {
				id,
				label: key,
				closable: true
			}
			tabs = [
				...tabs.slice(0, insertAt === -1 ? tabs.length : insertAt),
				newTab,
				...tabs.slice(insertAt === -1 ? tabs.length : insertAt)
			]
		}
		return id
	}

	function closeTab(id: string) {
		const idx = tabs.findIndex((t) => t.id === id)
		const tab = tabs[idx]
		if (!tab || tab.closable === false) return
		const wasActive = activeTabId === id
		tabs = tabs.filter((t) => t.id !== id)
		if (wasActive) {
			// Fall back to the previous tab (force, in case it's Preview in split).
			const fallback = tabs[Math.max(0, idx - 1)] ?? previewTab
			activateTab(fallback.id, { force: true })
		}
	}

	function reorderTabs(next: TabItem[]) {
		// Rebuild from the reordered `next` plus any tabs that bar didn't show
		// (e.g. files when the Preview-only right bar fires in split mode), with
		// Preview kept pinned at the end — so a reorder can never drop a tab.
		const seen = new Set(next.map((t) => t.id))
		const rest = tabs.filter((t) => !seen.has(t.id))
		tabs = [...next, ...rest].filter((t) => t.id !== PREVIEW_TAB_ID).concat(previewTab)
	}

	function toggleSplit() {
		splitState.val = !splitWithPreview
	}

	// Entering split, whether toggled or by the caller swapping `splitWithPreviewState`:
	// Preview leaves the left bar, so give the left pane the last file/runnable tab,
	// or the default file when none is open (this also boots the UI Builder iframe).
	// A swap to an unsplit state lands on Preview, the single-pane view's default; a
	// manual unsplit keeps the tab the user is on.
	let lastSplitState = untrack(() => splitState)
	$effect(() => {
		const state = splitState
		const split = splitWithPreview
		const swapped = state !== lastSplitState
		lastSplitState = state
		if (!split) {
			if (swapped) untrack(() => select({ kind: 'preview' }, { force: true }))
			return
		}
		untrack(() => {
			if (activeTabId !== PREVIEW_TAB_ID) return
			const lastUserTab = tabs
				.slice()
				.reverse()
				.find((t) => t.id !== PREVIEW_TAB_ID)
			if (lastUserTab) {
				activateTab(lastUserTab.id)
				return
			}
			const def = pickDefaultFile(files)
			if (def) select({ kind: 'file', path: def })
		})
	})
	let yamlEditorDrawer: Drawer | undefined = $state(undefined)

	// Sidebar: honor the user's `%` but never shrink below SIDEBAR_PX_MIN.
	// (svelte-splitpanes' minSize only blocks drag, so we clamp ourselves.)
	let rawSidebarSize = $state(15)
	let splitContainerWidth = $state(0)
	const SIDEBAR_PX_MIN = 160
	const sidebarMinPercent = $derived(paneMinPercent(splitContainerWidth, SIDEBAR_PX_MIN))
	const sidebarPanelSize = $derived(Math.max(rawSidebarSize, sidebarMinPercent))

	const ownSidebarCollapsed = useLocalStorageValue('raw-app-sidebar-collapsed', false, 'boolean')
	const sidebarCollapsed = $derived(sidebarCollapsedState ?? ownSidebarCollapsed)

	// Auto-compact when the editor opens in a narrow container: drop to the merged
	// single-pane view and retract the file sidebar. Applied once, on the first
	// measured layout — later resizes are the user's call. The sidebar is set without
	// persisting so a transient narrow open never overrides the saved preference.
	// Caller-owned layout state is left alone: its owner already picks a default
	// for the context it renders in.
	let rootWidth = $state(0)
	const NARROW_PX = 900
	let appliedNarrowDefault = false
	$effect(() => {
		const w = rootWidth
		if (appliedNarrowDefault || w <= 0) return
		appliedNarrowDefault = true
		if (compact || w < NARROW_PX) {
			if (!splitWithPreviewState) ownSplitWithPreview = false
			if (!sidebarCollapsedState) ownSidebarCollapsed.setWithoutPersist(true)
		}
	})

	function handleYamlApply(update: RawAppYamlUpdate) {
		if (update.summary !== undefined) {
			summary = update.summary
		}
		if (update.files !== undefined) {
			iframeFiles = undefined
			files = update.files
		}
		if (update.runnables !== undefined) {
			runnables = update.runnables
		}
		if (update.data !== undefined) {
			replaceData(update.data)
		}
		historyManager.manualSnapshot(files ?? {}, runnables, summary, data, true)
	}

	/** Replaces `data` from outside the editor (history, YAML). The policy sync writes the policy
	 * into `data`, so the policy takes the new values first or it puts the old ones straight back. */
	function replaceData(replacement: RawAppData) {
		const next = extractDataConfig({ data: replacement }) ?? { ...DEFAULT_DATA }
		data = next
		aiChatManager.datatableCreationPolicy = {
			...aiChatManager.datatableCreationPolicy,
			// As on load: data that names no data table leaves nothing to create tables in.
			enabled: next.datatable !== undefined,
			datatable: next.datatable,
			schema: next.schema,
			roles: next.roles
		}
	}

	let jobs: string[] = $state([])
	let jobsById: Record<string, JobById> = $state({})

	// Helper function to convert internal Runnable to BackendRunnable format
	function convertToBackendRunnable(key: string, runnable: Runnable): any | undefined {
		if (!runnable) return undefined

		const backendRunnable: any = {
			name: runnable.name ?? key
		}

		if (isRunnableByName(runnable)) {
			backendRunnable.type = 'inline'
			if (runnable.inlineScript) {
				// Map frontend language to backend API language
				let language = runnable.inlineScript.language
				// Backend API only supports 'bun' and 'python3' for inline scripts
				// Map TypeScript variants to 'bun'
				if (language === 'nativets' || language === 'deno') {
					language = 'bun'
				}
				backendRunnable.inlineScript = {
					language: language as 'bun' | 'python3',
					content: runnable.inlineScript.content ?? ''
				}
			}
			if (runnable.viewer_data_access) backendRunnable.viewerDataAccess = true
		} else if (isRunnableByPath(runnable)) {
			// Determine type based on runType
			if (runnable.runType === 'flow') {
				backendRunnable.type = 'flow'
			} else if (runnable.runType === 'hubscript') {
				backendRunnable.type = 'hubscript'
			} else if (runnable.runType === 'agent') {
				backendRunnable.type = 'agent'
			} else {
				backendRunnable.type = 'script'
			}
			backendRunnable.path = runnable.path
		}

		// Extract static inputs from fields
		if (runnable.fields) {
			const staticInputs: Record<string, any> = {}
			Object.entries(runnable.fields).forEach(([fieldKey, field]) => {
				if (field.type === 'static') {
					staticInputs[fieldKey] = field.value
				}
			})
			if (Object.keys(staticInputs).length > 0) {
				backendRunnable.staticInputs = staticInputs
			}
		}

		return backendRunnable
	}

	let iframeLoaded = $state(false) // @hmr:keep
	// The files the iframe holds: last posted to it, or last reported by it. Explicit
	// replacements (history, YAML) clear it so they are always sent: the iframe can
	// hold edits it hasn't reported yet, which a skip would leave in place.
	let iframeFiles: Record<string, string> | undefined
	// The builder announces on start that its language service runs no TS server plugins;
	// until then a config that does not parse stays out of it.
	let iframeReadsUnparsedConfigs = false
	const editorConfigs: EditorConfigMemory = {}
	const editorNotices = new Set<string>()
	// The builder may announce after the first files are sent. Until it has posted
	// anything, an unparsed-config notice waits: an announcing builder then receives
	// the config, and any other first message logs the notice.
	let uiBuilderSpoke = false
	let heldUnparsedNotices: string[] = []
	function logEditorNotice(line: string) {
		if (editorNotices.has(line)) return
		editorNotices.add(line)
		logs += `\n[editor] ${line}\n`
	}
	function editorFiles(newFiles: Record<string, string>) {
		return uiBuilderFiles(newFiles, {
			held: iframeFiles,
			unparsedConfigs: iframeReadsUnparsedConfigs,
			configs: editorConfigs,
			notice: (path, message) => {
				const line = `${path}: ${message}`
				if (message === UNPARSED_CONFIG_NOTICE && !uiBuilderSpoke) {
					if (!heldUnparsedNotices.includes(line)) heldUnparsedNotices.push(line)
				} else logEditorNotice(line)
			}
		})
	}
	// The document the user picked that `openInIframe` left for `populateFiles` to
	// open. It takes the keyboard only if it is still the document being opened.
	let iframeFocusPending: string | undefined
	// Last keystroke or click in the editor, or edit reported by the iframe. AI
	// edits only move the editor to their file once the user has paused this long.
	let lastUserInputAt = 0
	const USER_IDLE_MS = 3000
	// Briefly drops the `setActiveDocument` echo VS Code fires while we're
	// pushing the initial file set — the iframe auto-opens a default editor
	// during boot which we don't want to treat as a user-driven activation.
	let suppressSetActiveDocument = false
	let suppressTimer: ReturnType<typeof setTimeout> | undefined

	let sharedUiFiles: Record<string, string> = $state({})
	let sharedUiVersion = $state(0)
	let sharedUiLoaded = $state(false)

	async function loadSharedUi() {
		if (!opWorkspace) return
		try {
			const res = (await WorkspaceService.getSharedUi({
				workspace: opWorkspace
			})) as { files?: Record<string, string>; version?: number }
			sharedUiFiles = res.files ?? {}
			sharedUiVersion = res.version ?? 0
		} catch (e) {
			console.warn('Failed to load shared UI for raw app editor:', e)
			sharedUiFiles = {}
		} finally {
			sharedUiLoaded = true
		}
	}

	function setSharedUiInIframe() {
		const filesSnap = $state.snapshot(sharedUiFiles)
		iframe?.contentWindow?.postMessage(
			{
				type: 'setSharedUi',
				files: filesSnap,
				version: sharedUiVersion
			},
			window.location.origin
		)
	}

	// `wmill.ts` is generated inside the iframe from `populateRunnables`' dts: the
	// sidebar lists it and the iframe can open it, but it is never a key of `files`.
	// Every "does this document exist?" test has to allow for that.
	function isOpenableDocument(path: string) {
		return path === WMILL_TS_PATH || (files ?? {})[path] !== undefined
	}

	function populateFiles() {
		if (files) {
			// `files` is reassigned with unchanged content (the session draft sync, history
			// restores, the iframe's own reports). Re-sending it makes the iframe reopen its
			// document and rewrite the files under the user's cursor.
			if (iframeFiles && deepEqual(editorFiles(files), iframeFiles)) return
			suppressSetActiveDocument = true
			if (suppressTimer !== undefined) clearTimeout(suppressTimer)
			suppressTimer = setTimeout(() => {
				suppressSetActiveDocument = false
				suppressTimer = undefined
			}, 500)
			const doc = untrack(() => iframeDocument)
			if (doc !== undefined && isOpenableDocument(doc)) {
				setFilesAndSelectInIframe(files, doc)
			} else {
				// Deleted or renamed away since we last told the iframe to open it;
				// asking for a path that no longer exists errors in VS Code.
				iframeDocument = undefined
				setFilesInIframe(files)
			}
		}
	}
	function setFilesInIframe(newFiles: Record<string, string>) {
		const target = iframe?.contentWindow
		if (!target) return
		const files = editorFiles(newFiles)
		iframeFiles = files
		iframeFocusPending = undefined
		buildTracker.start()
		target.postMessage(
			{
				type: 'setFiles',
				files: files
			},
			window.location.origin
		)
	}

	function setFilesAndSelectInIframe(newFiles: Record<string, string>, pathToSelect: string) {
		iframeDocument = pathToSelect
		const target = iframe?.contentWindow
		if (!target) return
		const files = editorFiles(newFiles)
		iframeFiles = files
		const focus = iframeFocusPending === pathToSelect
		iframeFocusPending = undefined
		buildTracker.start()
		target.postMessage(
			{
				type: 'setFilesAndSelect',
				files: files,
				pathToSelect: pathToSelect,
				focus
			},
			window.location.origin
		)
	}

	function populateRunnables() {
		iframe?.contentWindow?.postMessage(
			{
				type: 'setRunnables',
				dts: genWmillTs(runnables)
			},
			window.location.origin
		)
	}

	onMount(() => {
		aiChatManager.saveAndClear()
		aiChatManager.changeMode(AIMode.APP)
		rawAppLintStore.enable()
		loadSharedUi()

		// Initialize aiChatManager.datatableCreationPolicy from stored data
		aiChatManager.datatableCreationPolicy = {
			enabled: data.datatable !== undefined,
			datatable: data.datatable,
			schema: data.schema,
			roles: data.roles
		}

		// Start auto-snapshot
		historyManager.startAutoSnapshot(() => ({
			files: files ?? {},
			runnables,
			summary,
			data
		}))

		return () => {
			rawAppLintStore.disable()
			historyManager.destroy()
		}
	})

	// Sync data with aiChatManager.datatableCreationPolicy (bidirectional)
	$effect(() => {
		// Read the current policy from aiChatManager
		const policy = aiChatManager.datatableCreationPolicy
		// Only update if different to avoid infinite loops
		if (
			data.datatable !== policy.datatable ||
			data.schema !== policy.schema ||
			// By value: the policy holds its own proxy of the same map.
			JSON.stringify(data.roles) !== JSON.stringify(policy.roles)
		) {
			data.datatable = policy.datatable
			data.schema = policy.schema
			data.roles = policy.roles
		}
	})

	$effect(() => {
		function lint(): LintResult {
			const snapshot = rawAppLintStore.getSnapshot()

			// Convert MonacoLintError[] to string[] for each runnable
			const backendErrors: Record<string, string[]> = {}
			const backendWarnings: Record<string, string[]> = {}

			for (const [key, errors] of Object.entries(snapshot.errors)) {
				backendErrors[key] = errors.map((e) => `Line ${e.startLineNumber}: ${e.message}`)
			}

			for (const [key, warnings] of Object.entries(snapshot.warnings)) {
				backendWarnings[key] = warnings.map((w) => `Line ${w.startLineNumber}: ${w.message}`)
			}

			// Count total errors and warnings
			const errorCount = Object.values(snapshot.errors).reduce((acc, arr) => acc + arr.length, 0)
			const warningCount = Object.values(snapshot.warnings).reduce(
				(acc, arr) => acc + arr.length,
				0
			)

			return {
				errors: {
					frontend: {},
					backend: backendErrors
				},
				warnings: {
					frontend: {},
					backend: backendWarnings
				},
				errorCount,
				warningCount
			}
		}
		return aiChatManager.setAppHelpers({
			lint,
			listFrontendFiles: () => {
				return [...Object.keys(files ?? {}), '/wmill.d.ts']
			},
			getFrontendFile: (path) => {
				if (path === '/wmill.d.ts') {
					return genWmillTs(runnables)
				}
				return $state.snapshot((files ?? {})[path])
			},
			getFrontendFiles: () => {
				const frontendFiles = {
					...$state.snapshot(files ?? {}),
					'/wmill.d.ts': genWmillTs(runnables)
				}
				return frontendFiles
			},
			setFrontendFile: (path, content): LintResult => {
				console.log('setting frontend file', path, `${content.length} chars`)
				if (!files) {
					files = {}
				}
				files[path] = content
				// Follow the AI to the file it edits, but never pull a user who is editing
				// off their file. The files effect sends the content.
				if (Date.now() - lastUserInputAt < USER_IDLE_MS) ensureFileTab(path)
				else select({ kind: 'file', path })
				return lint()
			},
			deleteFrontendFile: (path) => {
				if (!files) {
					files = {}
				}
				delete files[path]
			},
			listBackendRunnables: () => {
				return Object.entries(runnables).map(([key, runnable]) => ({
					key,
					name: runnable?.name ?? key
				}))
			},
			getBackendRunnable: (key) => {
				return convertToBackendRunnable(key, runnables[key])
			},
			getBackendRunnables: () => {
				const backendRunnables: Record<string, any> = {}
				Object.entries(runnables).forEach(([key, runnable]) => {
					const converted = convertToBackendRunnable(key, runnable)
					if (converted) {
						backendRunnables[key] = converted
					}
				})
				return backendRunnables
			},
			setBackendRunnable: async (key, runnable): Promise<LintResult> => {
				if (runnable.type === 'inline' && runnable.inlineScript) {
					runnables[key] = {
						name: runnable.name,
						type: 'inline',
						inlineScript: {
							content: runnable.inlineScript.content,
							language: runnable.inlineScript.language
						},
						...((runnable.viewerDataAccess ?? runnables[key]?.viewer_data_access) && {
							viewer_data_access: true
						}),
						fields: runnable.staticInputs
							? Object.fromEntries(
									Object.entries(runnable.staticInputs).map(([k, v]) => [
										k,
										{ type: 'static', value: v, fieldType: 'object' }
									])
								)
							: {}
					}
				} else if (runnable.path) {
					runnables[key] = {
						name: runnable.name,
						type: 'path',
						runType: runnable.type as PathRunType,
						path: runnable.path,
						fields: runnable.staticInputs
							? Object.fromEntries(
									Object.entries(runnable.staticInputs).map(([k, v]) => [
										k,
										{ type: 'static', value: v, fieldType: 'object' }
									])
								)
							: {},
						schema: {}
					}
				}
				populateRunnables()

				// Switch UI to show this runnable so Monaco can analyze it
				select({ kind: 'runnable', key })

				// Wait 2 seconds for Monaco to analyze the code
				await new Promise((resolve) => setTimeout(resolve, 1000))

				return lint()
			},
			deleteBackendRunnable: (key) => {
				delete runnables[key]
				rawAppLintStore.clearDiagnostics(key)
				populateRunnables()
			},
			getFiles: () => {
				return {
					frontend: $state.snapshot(files ?? {}),
					backend: aiChatManager.appAiChatHelpers?.getBackendRunnables() ?? {}
				}
			},
			getSelectedContext: () => {
				return createAppSelectedContext({
					inspectorElement: inspectorElement,
					clearInspector: clearInspectorSelection,
					codeSelection: codeSelection,
					clearCodeSelection: () => {
						codeSelection = undefined
					}
				})
			},
			snapshot: () => {
				// Force create snapshot for AI - it needs a restore point
				return (
					historyManager.manualSnapshot(files ?? {}, runnables, summary, data, true)?.id ??
					historyManager.getId()
				)
			},
			revertToSnapshot: (id: number) => {
				console.log('reverting to snapshot', id)
				handleHistorySelect(id)
			},
			listDatatableTables: async (): Promise<AppDatatableMetadata[]> => {
				if (!opWorkspace) {
					return []
				}

				// A data table the app uses through a role is listed as that role, so the AI sees
				// what the app's own queries reach.
				const workspace = opWorkspace
				const tables = await WorkspaceService.listDataTableTables({ workspace })
				// Only data tables that still exist: `data.roles` can outlive a removed or renamed one,
				// and the server answers a `role_for` naming nothing with a 404.
				const roled = Object.entries(data.roles ?? {}).filter(([dt]) =>
					tables.some((t) => t.datatable_name === dt)
				)
				const roledTables = await Promise.all(
					roled.map(([roleFor, role]) =>
						WorkspaceService.listDataTableTables({
							workspace,
							datatableName: roleFor,
							roleFor,
							role
						})
					)
				)
				const merged = tables.map((entry) => {
					const i = roled.findIndex(([dt]) => dt === entry.datatable_name)
					return i === -1
						? entry
						: (roledTables[i].find((t) => t.datatable_name === entry.datatable_name) ?? entry)
				})
				return filterDatatableTables(merged)
			},
			getDatatableTableSchema: async (
				datatableName: string,
				schemaName: string,
				tableName: string
			): Promise<Record<string, string>> => {
				if (!opWorkspace) {
					return {}
				}

				if (!isDatatableTableWhitelisted(datatableName, schemaName, tableName)) {
					const tableRef = formatDataTableRef({
						datatable: datatableName,
						schema: schemaName === 'public' ? undefined : schemaName,
						table: tableName
					})
					throw new Error(`Table '${tableRef}' is not configured in this app`)
				}

				const schema = await WorkspaceService.getDataTableTableSchema({
					workspace: opWorkspace,
					datatableName,
					schemaName,
					tableName,
					role: appDatatableRole(data.roles, datatableName)
				})
				return schema.columns
			},
			getAvailableDatatableNames: (): string[] => {
				// Get unique datatable names from dataTableRefs
				return [...dataTableWhitelist.datatables]
			},
			execDatatableSql: async (
				datatableName: string,
				sql: string,
				newTable?: { schema: string; name: string }
			): Promise<{ success: boolean; result?: Record<string, any>[]; error?: string }> => {
				if (!opWorkspace) {
					return { success: false, error: 'Workspace not available' }
				}

				try {
					// The same role the app's runnables use, so a table the AI creates belongs to it.
					const role = appDatatableRole(data.roles, datatableName)
					const result = await runScriptAndPollResult(
						{
							workspace: opWorkspace,
							requestBody: {
								language: 'postgresql',
								content: sql,
								args: { database: datatableReference(datatableName, role) }
							}
						},
						writingJobOptions
					)

					// If newTable was specified and the query succeeded, add it to data.tables
					if (newTable) {
						const newRef = formatDataTableRef({
							datatable: datatableName,
							schema: newTable.schema === 'public' ? undefined : newTable.schema,
							table: newTable.name
						})
						// Only add if not already present
						if (!data.tables.includes(newRef)) {
							data.tables = [...data.tables, newRef]
							// Clear the cached schema so it gets refreshed with the new table
							const resourcePath = `datatable://${datatableName}`
							delete $dbSchemas[resourcePath]
							delete $dbSchemas[`${opWorkspace}:${resourcePath}`]
							// The DB manager keys its cache by the role it connected as too.
							for (const key of Object.keys($dbSchemas)) {
								if (key.startsWith(`${opWorkspace}:${resourcePath}?role=`)) {
									delete $dbSchemas[key]
								}
							}
						}
					}

					void aiChatManager.refreshDatatables()

					// Check if result is an array (SELECT) or something else
					if (Array.isArray(result)) {
						return { success: true, result }
					} else {
						return { success: true, result: [] }
					}
				} catch (e) {
					const errorMsg = e instanceof Error ? e.message : String(e)
					return { success: false, error: errorMsg }
				}
			},
			addTableToWhitelist: (datatableName: string, schemaName: string, tableName: string) => {
				// Format the table reference
				const newRef = formatDataTableRef({
					datatable: datatableName,
					schema: schemaName === 'public' ? undefined : schemaName,
					table: tableName
				})
				// Only add if not already present
				if (!data.tables.includes(newRef)) {
					data.tables = [...data.tables, newRef]
					void aiChatManager.refreshDatatables()
				}
			}
		})
	})
	// Write these through `select` only.
	let selectedRunnable: string | undefined = $state(undefined)
	let selectedDocument: string | undefined = $state(undefined)
	// The document the UI Builder iframe has open. Tracks the selection while a
	// file is selected, but outlives switching to a runnable or Preview so a
	// reload reopens what the user was editing.
	let iframeDocument: string | undefined = $state(undefined)
	let inspectorElement: InspectorElementInfo | undefined = $state(undefined)
	let codeSelection: AppCodeSelectionElement | undefined = $state(undefined)

	let modules = $state({}) as Modules

	// Normalize Windows-style path separators to Linux-style
	function normalizeFilePaths(
		filesObj: Record<string, string> | undefined
	): Record<string, string> {
		if (!filesObj) return {}
		return Object.fromEntries(
			Object.entries(filesObj).map(([path, content]) => [path.replace(/\\/g, '/'), content])
		)
	}

	function listener(e: MessageEvent) {
		// The detached preview window asks for the build every time it (re)loads,
		// including a manual browser refresh — its app-preview.html shell starts
		// blank and the one-shot `load` feed can't survive the tab reloading
		// itself. Re-feed it here so it repaints. Gated to our own window handle
		// AND a same-origin sender: the preview runs user app code that can
		// navigate the window away, and a cross-origin doc must not be able to
		// trigger a bundle replay (the build can carry app source/secrets).
		if (
			e.data?.type === 'appPreviewReady' &&
			e.source === externalPreviewWindow &&
			e.origin === window.location.origin
		) {
			externalPreviewReady = true
			feedExternalPreview()
			return
		}

		const relayed = e.source === externalPreviewWindow && e.data?.type === RAW_APP_PREVIEW_RELAY
		const data = relayed ? e.data.data : e.data
		// A sandboxed shell came up, inline or (relayed by its controller) popped out.
		if (data?.type === 'windmill:ready') {
			const port = e.ports?.[0]
			if (!sandboxed || !port || data.nonce !== handshakeNonce) return
			if (e.source === previewIframe?.contentWindow) {
				previewPort = port
				onPreviewShellReady()
			} else if (relayed) {
				externalPreviewPort = port
				externalPreviewReady = true
				feedExternalPreview()
			}
			return
		}
		// A sandboxed app's localStorage write, inline or popped out.
		if (
			data?.type === 'wm_ls_op' &&
			sandboxed &&
			(relayed || e.source === previewIframe?.contentWindow)
		) {
			applyRawAppStorageOp(previewStorageKey, data)
			return
		}
		if (relayed) return

		// Two children speak to us now: the UI Builder iframe (source editor)
		// and the preview iframe (rendered user app). Gate by source so they
		// can't be confused or spoofed.
		const fromUiBuilder = e.source === iframe?.contentWindow
		const fromPreview = e.source === previewIframe?.contentWindow
		if (!fromUiBuilder && !fromPreview) return

		if (fromUiBuilder) uiBuilderWindow = e.source as Window
		if (fromUiBuilder && !uiBuilderSpoke) {
			uiBuilderSpoke = true
			const held = heldUnparsedNotices
			heldUnparsedNotices = []
			if (e.data.type !== 'editorCapabilities') held.forEach(logEditorNotice)
		}

		// Build output: UI Builder finished bundling. Cache it and forward to
		// the preview iframe so it renders the new app.
		if (fromUiBuilder && e.data.type === 'preview') {
			lastBuild = { css: e.data.css, js: e.data.js }
			feedPreviewIframe(lastBuild)
			syncExternalPreview()
			// Give the fed app a moment to run, so a console read after the wait sees its output.
			const gen = buildTracker.generation
			setTimeout(() => buildTracker.settle(gen), PREVIEW_SETTLE_MS)
			return
		}

		// Build/bundler logs from the UI Builder iframe — rendered as an
		// overlay inside the preview pane (see the panel below). Two
		// shapes are accepted: a full snapshot (`setLogs`) for backwards
		// compat, and an incremental delta (`appendLogs`) used during
		// heavy bundler activity to avoid O(n²) postMessage traffic.
		if (fromUiBuilder && e.data.type === 'setLogs') {
			logs = String(e.data.logs ?? '')
			return
		}
		if (fromUiBuilder && e.data.type === 'appendLogs') {
			logs += String(e.data.delta ?? '')
			return
		}

		// `message: undefined` arrives on the next successful build and clears the banner.
		if (fromUiBuilder && e.data.type === 'buildError') {
			buildError = typeof e.data.message === 'string' ? e.data.message : undefined
			// A successful build settles once the preview has it (see `preview` above).
			if (buildError !== undefined) buildTracker.settle()
			return
		}

		if (fromPreview && typeof e.data.requestId === 'string') {
			resolvePendingPreviewRequest(e.data.requestId, e.data)
			return
		}
		if (fromPreview && e.data.type === 'previewScroll') {
			updateInlinePromptPos()
			return
		}
		// Escape inside the preview exits inspect mode, and also dismisses a lingering
		// green "selected" overlay after a pick (which auto-disables hover).
		if (fromPreview && e.data.type === 'previewEscape') {
			if (inspectorEnabled || inspectorElement || previewSelectors.length > 0) {
				disableInspector()
			}
			return
		}

		// The build ran without mounting the app, so the preview is blank with
		// nothing to report — surfaced as a hint naming the missing mount call.
		// `renderAppeared` withdraws it if a mount lands after the grace window.
		if (fromPreview && e.data.type === 'emptyRender') {
			emptyRender = true
			return
		}
		if (fromPreview && e.data.type === 'renderAppeared') {
			emptyRender = false
			return
		}

		// Uncaught error/rejection from the rendered app — surfaced in the preview
		// overlay so a runtime crash isn't a silent blank error.
		if (fromPreview && e.data.type === 'runtimeError') {
			runtimeError =
				typeof e.data.message === 'string' && e.data.message
					? e.data.message
					: 'Unknown runtime error'
			return
		}

		// Inspector events come exclusively from the preview iframe.
		if (fromPreview && e.data.type === 'inspectorSelect') {
			// Only a pick the user is making: the preview runs the app's code, which can post
			// this on its own.
			if (!inspectorEnabled) return
			const element = parseInspectorElement(e.data.element)
			if (!element) {
				console.warn(
					'The preview reported a picked element of an unexpected shape or size; it was not attached.'
				)
				return
			}
			inspectorElement = element
			// Session preview: forward the pick so it can be attached to the chat as a
			// selector context chip (the app-mode SelectedContext path is separate).
			// App mode picks one element then exits; the session stays on to keep
			// picking (the chip list, not the harness, holds the selection). Shift
			// held → add to the selection; a plain click replaces it.
			if (onInspectorSelect) onInspectorSelect(inspectorElement, !!e.data.additive)
			else {
				inspectorEnabled = false
				// The preview keeps picking until told to stop.
				postToPreview({ type: 'inspectorDisable' })
			}
			return
		}
		if (fromPreview && e.data.type === 'inspectorDeselect') {
			// User clicked × on a selected overlay in the preview — drop that chip.
			if (typeof e.data.selector === 'string') onInspectorDeselect?.(e.data.selector)
			if (!onInspectorSelect && e.data.selector === inspectorElement?.path) {
				inspectorElement = undefined
			}
			return
		}
		if (fromPreview && e.data.type === 'inspectorClear') {
			if (previewClearsToSkip > 0) {
				previewClearsToSkip--
				// The shell dropped its outlines along with the old DOM.
				postToPreview({ type: 'inspectorSetSelection', selectors: [...previewSelectors] })
				return
			}
			inspectorElement = undefined
			// A rebuild invalidates the selection — clear all session chips.
			onInspectorClearAll?.()
			return
		}

		// Everything below this point is editor metadata from the UI Builder.
		if (!fromUiBuilder) return

		if (e.data.type === 'editorCapabilities') {
			iframeReadsUnparsedConfigs = e.data.tsServerPlugins === false
			if (iframeFiles) populateFiles()
		} else if (e.data.type === 'setFiles') {
			// Normalize Windows-style path separators to Linux-style
			const normalizedFiles = normalizeFilePaths(e.data.files)
			const nextFiles = filesFromUiBuilder(normalizedFiles, iframeFiles, files, editorConfigs)
			iframeFiles = { ...normalizedFiles }
			// Only mark pending changes if files actually changed (ignore echo from setFilesInIframe)
			if (!deepEqual(files, nextFiles)) {
				files = nextFiles
				lastUserInputAt = Date.now()
				historyManager.markPendingChanges()
			}
		} else if (e.data.type === 'filesFlushed') {
			flushWaiters.get(e.data.id)?.()
			flushWaiters.delete(e.data.id)
		} else if (e.data.type === 'updateModules') {
			modules = e.data.modules
		} else if (e.data.type === 'setActiveDocument') {
			if (suppressSetActiveDocument) return
			// Normalize Windows-style path separators to Linux-style
			const activePath: string | undefined = e.data.path?.replace(/\\/g, '/')
			if (!activePath) return
			iframeDocument = activePath
			// Follow VS Code's document only while the iframe is the visible surface
			// (behind a runnable tab it must not steal the selection), plus at boot
			// in split mode where no file tab exists yet. `notifyIframe: false`
			// keeps us from echoing the move back at it.
			const bootIntoFirstFile = splitWithPreview && activeTabKind === 'preview' && tabs.length === 1
			if (activeTabKind === 'file' || bootIntoFirstFile) {
				select({ kind: 'file', path: activePath }, { notifyIframe: false })
			} else {
				ensureFileTab(activePath)
			}
		} else if (e.data.type === 'editorSelection') {
			// Handle code selection from the iframe editor
			const selection = e.data.selection
			if (selection === null) {
				// Selection cleared
				codeSelection = undefined
			} else {
				// Normalize path
				const normalizedPath = selection.path?.replace(/\\/g, '/')
				codeSelection = {
					type: 'app_code_selection',
					source: normalizedPath,
					sourceType: 'frontend',
					title: `${normalizedPath}:L${selection.range.startLine}-L${selection.range.endLine}`,
					content: selection.content,
					startLine: selection.range.startLine,
					endLine: selection.range.endLine,
					startColumn: selection.range.startColumn,
					endColumn: selection.range.endColumn
				}
			}
		}
	}

	// Our own origin, or the handshake port when sandboxed — never '*': user app code
	// can navigate the preview elsewhere, and the build can carry app source/secrets.
	function postToPreview(msg: Record<string, unknown>) {
		if (sandboxed) previewPort?.postMessage(msg)
		else previewIframe?.contentWindow?.postMessage(msg, window.location.origin)
	}

	function postToExternalPreview(msg: Record<string, unknown>) {
		if (!externalPreviewWindow || externalPreviewWindow.closed) {
			externalPreviewWindow = null
			externalPreviewReady = false
			return
		}
		if (sandboxed) externalPreviewPort?.postMessage(msg)
		else externalPreviewWindow.postMessage(msg, window.location.origin)
	}

	// The shell turns this into `window.process.env`, which a bundled
	// `windmill-client` reads at module load. Gated and scoped exactly like a
	// deployed app — sandbox off or no scopes means no env at all — so preview hits
	// the same 403s, and the same misconfiguration, as the deployed bundle. Sent with
	// every build, tokenless included: the shell reuses one realm across builds, so
	// omitting it would leave an old token in place.
	type PreviewSdk = { token: string; baseUrl: string; workspace: string }
	let previewSdk: PreviewSdk | undefined = undefined
	// The setup the preview last started from; an unchanged one is not redone.
	let previewSdkKey: string | undefined = undefined
	// Bumped on every new setup: only the newest mint's answer is used. Toggling scopes
	// starts a new mint while an older one is in flight, and toggling back recreates the
	// same key, so a key check alone would let an out-of-order answer hand the preview
	// the wrong scope set, restore a removed token, or start a preview since declined.
	let previewSdkGeneration = 0
	// Holds the build back between dropping a credential and settling its
	// replacement, so the app mounts once — with the final credential — instead of
	// once tokenless and again tokenful, running mount-time side effects twice.
	let previewSdkPending = $state(false)
	// Holds the app back (with `previewSdkPending`) until the viewer answers.
	let sdkPrompt = $state<{ scopes: string[]; ws: string; declined: boolean } | undefined>(undefined)
	// What Continue granted in this editor session, kept the way a loaded deployed
	// app keeps its token: only a scope beyond it asks again.
	let sessionSdkConsent: { ws: string; scopes: string[] } | undefined = undefined

	/** Discard the running app. The shell resets the DOM but keeps the JavaScript
	 * realm, so only a reload drops the old bundle's timers, listeners and the
	 * token its client captured at module load. */
	function restartPreviewRealm() {
		if (!previewShellUrl) return
		if (lastBuild) {
			previewIframeLoaded = false
			previewPort = undefined
			if (previewIframe) previewIframe.src = previewShellUrl
		}
		// Even with nothing built yet: toggling isolation swaps the kind of page the
		// detached window must hold, and only this puts the right one there.
		if (externalPreviewWindow && !externalPreviewWindow.closed) {
			externalPreviewReady = false
			externalPreviewPort = undefined
			// User app code can navigate this window elsewhere, which makes its
			// location cross-origin and unreachable — that document holds no token.
			try {
				externalPreviewWindow.location.replace(
					sandboxed ? getPreviewControllerUrl() : previewShellUrl
				)
			} catch (_) {}
		}
	}

	/** Settle the credential and let the app start: the reloaded shells replay the
	 * build themselves (on `load` or their handshake), so this only covers a shell
	 * already back up. */
	function applyPreviewSdk(sdk: PreviewSdk | undefined) {
		previewSdk = sdk
		previewSdkPending = false
		if (lastBuild) feedPreviewIframe(lastBuild)
		syncExternalPreview()
	}

	$effect(() => {
		// Frontend SDK access is sandbox-only, so isolation off gets no credential
		// here either, however the policy's scope list reads.
		const scopes = policy?.sandbox === true ? (policy?.frontend_sdk_scopes ?? []) : []
		const ws = opWorkspace
		// `sandboxed` too: toggling it swaps the shell, which is a new realm.
		const key = `${sandboxed}|${ws ?? ''}|${scopes.join(',')}`
		if (key === previewSdkKey) return
		previewSdkKey = key
		previewSdkGeneration++
		// Drop the old credential before asking for its replacement, never after:
		// a mint is asynchronous, and until it answers the running preview — and
		// any build fed meanwhile — would keep scopes the policy just removed, or
		// a token for the workspace we just left.
		const willMint = scopes.length > 0 && !!ws
		previewSdkPending = willMint
		previewSdk = undefined
		sdkPrompt = undefined
		restartPreviewRealm()
		if (!willMint) return
		// Ask before the app's code runs, as the deployed app does: the token acts
		// as whoever has the editor open.
		const granted =
			(sessionSdkConsent?.ws === ws && sdkConsentCovers(sessionSdkConsent.scopes, scopes)) ||
			untrack(() => hasStoredSdkConsent($userStore?.email ?? '', ws, path, scopes, true))
		if (granted) {
			mintPreviewSdkToken(scopes, ws)
		} else {
			sdkPrompt = { scopes, ws, declined: false }
			if (externalPreviewWindow && !externalPreviewWindow.closed) {
				untrack(() => select({ kind: 'preview' }))
			}
		}
	})

	$effect(() => {
		sdkPrompt?.declined
		untrack(syncExternalPreviewNotice)
	})

	function syncExternalPreviewNotice() {
		if (!sandboxed || !externalPreviewWindow || externalPreviewWindow.closed) return
		const text = !sdkPrompt
			? ''
			: sdkPrompt.declined
				? 'The preview is blocked until you grant the permissions this app declares. You can review them in the editor window.'
				: 'This app is waiting for you to approve its permissions in the editor window.'
		externalPreviewWindow.postMessage({ type: PREVIEW_NOTICE, text }, window.location.origin)
	}

	async function onSdkConsentContinue(dontAskAgain: boolean) {
		if (!sdkPrompt) return
		const { scopes, ws } = sdkPrompt
		sdkPrompt = undefined
		// Recorded on the click, as the deployed app does, so a scope edit reverted while
		// this mint is in flight is still approved and does not ask again.
		sessionSdkConsent = { ws, scopes }
		if (!(await mintPreviewSdkToken(scopes, ws))) return
		const viewer = $userStore?.email
		if (dontAskAgain && viewer) storeSdkConsent(viewer, ws, path, scopes, true)
	}

	async function mintPreviewSdkToken(scopes: string[], ws: string) {
		const generation = previewSdkGeneration
		try {
			const token = await AppService.mintPreviewSdkToken({
				workspace: ws,
				requestBody: { path, scopes }
			})
			if (generation !== previewSdkGeneration) return false
			applyPreviewSdk({ token, baseUrl: window.location.origin, workspace: ws })
			return true
		} catch (e) {
			// Already tokenless — the effect cleared the env before calling us — so
			// this only releases the build. The key stays set, so a failed mint is not
			// retried until the scopes or workspace actually change.
			console.warn('Could not mint a preview SDK token', e)
			if (generation === previewSdkGeneration) applyPreviewSdk(undefined)
			return false
		}
	}

	function syncExternalPreview() {
		if (previewSdkPending || previewUserPending || !externalPreviewReady) return
		if (lastBuild) {
			postToExternalPreview({
				type: 'preview',
				css: lastBuild.css,
				js: lastBuild.js,
				ctx: previewCtx(),
				sdk: previewSdk,
				storage: previewStorage()
			})
		}
	}

	// Feed a build into the inline preview iframe. Clears the previous run's
	// overlays first: a fresh render supersedes the old crash or blank, and
	// app-preview.html re-posts if the new render fails the same way.
	function feedPreviewIframe(build: { css: string; js: string }) {
		// Between dropping a credential and settling its replacement the shell stays
		// blank; whichever settles last — the mint or the shell's own `load` — starts
		// the app. Same for a shell still reloading: it replays once ready.
		if (previewSdkPending || previewUserPending || !previewIframeLoaded) return
		runtimeError = undefined
		emptyRender = false
		if (
			!previewShellBuild ||
			(previewShellBuild.css === build.css && previewShellBuild.js === build.js)
		) {
			previewClearsToSkip++
		}
		previewShellBuild = build
		postToPreview({
			type: 'preview',
			css: build.css,
			js: build.js,
			ctx: previewCtx(),
			sdk: previewSdk,
			storage: previewStorage()
		})
	}

	// In a session pane the page's query is the session's (`?session=…`), not the app's.
	const inSessionPane = !!getContext('aiChatManager')

	// The deployed app's `window.ctx`: the viewer's membership in the app's workspace.
	function previewCtx() {
		return rawAppCtx(
			$state.snapshot(operatingUser.current),
			opWorkspace,
			path,
			inSessionPane ? '' : window.location.search
		)
	}

	// A build fed before the viewer is known keeps that viewer until the next one. A failed
	// lookup also settles this: the app then runs with no viewer, as we don't know who it is.
	const previewUserPending = $derived(!!opWorkspace && !operatingUser.resolved(opWorkspace))
	$effect(() => {
		if (previewUserPending) return
		untrack(() => {
			if (lastBuild) feedPreviewIframe(lastBuild)
			syncExternalPreview()
		})
	})

	// The shell seeds a fresh document's storage shim from this; unsandboxed
	// previews use real storage and get none.
	function previewStorage() {
		return sandboxed ? readRawAppStorage(previewStorageKey) : undefined
	}

	// Full (re)feed of the detached window: theme first, then the build. Used
	// when (re)attaching to a window — open, focus-reuse, load, handshake — so
	// it always matches the editor's current state. Plain rebuilds use
	// `syncExternalPreview` alone (the theme hasn't changed).
	function feedExternalPreview() {
		postToExternalPreview({ type: 'setDarkMode', dark: darkMode, variant: darkVariant })
		syncExternalPreviewNotice()
		syncExternalPreview()
	}

	// Don't leave a detached preview behind when the editor goes away, by
	// unmounting or by its tab reloading or closing (`pagehide`, which skips
	// `onDestroy`): it would stop receiving builds, and its document is a blob
	// URL owned by this page, so refreshing it gives "not found".
	function closeExternalPreview() {
		if (externalPreviewWindow && !externalPreviewWindow.closed) externalPreviewWindow.close()
		externalPreviewWindow = null
	}
	onDestroy(closeExternalPreview)

	function openExternalPreview() {
		// Reuse an already-open window instead of spawning duplicates.
		if (externalPreviewWindow && !externalPreviewWindow.closed) {
			externalPreviewWindow.focus()
			feedExternalPreview()
			return
		}
		// Scope the window name per app path so two open editors don't fight over
		// (or take over / close) one shared OS-level preview window.
		if (!previewShellUrl) {
			sendUserToast('The app preview is not available', true)
			return
		}
		const win = window.open(
			sandboxed ? getPreviewControllerUrl() : previewShellUrl,
			`windmillRawAppPreview:${encodeURIComponent(path)}`
		)
		if (!win) {
			sendUserToast('Could not open the preview window (popup blocked?)', true)
			return
		}
		externalPreviewWindow = win
		externalPreviewReady = false
		// The sandboxed shell announces itself through its controller's relay.
		if (sandboxed) return
		// Initial feed: fires once when the freshly opened tab loads. This is the
		// only feed path against an app-preview.html that predates the
		// `appPreviewReady` handshake, so the window isn't blank on first open
		// regardless of the pinned UI Builder artifact. A manual refresh is
		// covered separately by the handshake in `listener` (this listener is
		// bound to the now-stale document and won't fire again).
		win.addEventListener('load', () => {
			externalPreviewReady = true
			feedExternalPreview()
		})
	}

	// The UI Builder reports edits to `files` on a debounce of up to 1 s; `flushFiles` makes
	// it post what it holds and ack. Its `setFiles` arrives first, so `files` is current once
	// this resolves. Only a builder that has posted to this iframe's window is asked: one
	// still loading has no edits, and would never ack. A builder that never acks (one that
	// predates `flushFiles`, or crashed) must not hold the deploy: after the timeout, `files`
	// is used as it stands.
	let uiBuilderWindow: Window | undefined = undefined
	const flushWaiters = new Map<string, () => void>()
	onDestroy(() => flushWaiters.forEach((resolve) => resolve()))
	function flushUiBuilderFiles(): Promise<void> {
		const target = iframe?.contentWindow
		if (!target || target !== uiBuilderWindow) return Promise.resolve()
		const id = randomUUID()
		return new Promise((resolve) => {
			const timeout = setTimeout(() => {
				flushWaiters.delete(id)
				resolve()
			}, 2000)
			flushWaiters.set(id, () => {
				clearTimeout(timeout)
				resolve()
			})
			target.postMessage({ type: 'flushFiles', id }, window.location.origin)
		})
	}

	// Bundles the current files and returns them with the bundle, so the deploy stores the
	// source its JS was built from. The UI Builder's own preview build can't serve: it may
	// predate the latest edits, and before its first build it has no JS at all. The editor
	// stays editable during the build, so files that changed meanwhile are bundled again:
	// the reload after a deploy would otherwise drop those edits. Files still changing after
	// the last build fail the deploy for the same reason.
	async function getBundle(): Promise<{ css: string; js: string; files: Record<string, string> }> {
		if (!opWorkspace) throw new Error('No workspace to build the app in')
		sendUserToast('Building the app before deploying…')
		await flushUiBuilderFiles()
		let bundledFiles = $state.snapshot(files) ?? {}
		for (let attempt = 0; attempt < 3; attempt++) {
			let bundle: { css: string; js: string }
			try {
				bundle = await bundleRawAppDraft({
					workspace: opWorkspace,
					files: bundledFiles,
					sharedUiFiles: sharedUiLoaded ? $state.snapshot(sharedUiFiles) : undefined,
					bundlerType
				})
			} catch (e) {
				throw new Error(
					`The app build failed, so there is nothing to deploy:\n${e instanceof Error ? e.message : String(e)}`
				)
			}
			await flushUiBuilderFiles()
			const current = $state.snapshot(files) ?? {}
			if (JSON.stringify(current) === JSON.stringify(bundledFiles)) {
				return { ...bundle, files: bundledFiles }
			}
			bundledFiles = current
		}
		throw new Error(
			'The app kept changing while it was being built. Deploy again once you have finished editing.'
		)
	}

	// The preview may be an opaque-origin document, so everything the editor reads
	// from it is a request the shell answers, correlated by requestId.
	const PREVIEW_REQUEST_TIMEOUT_MS = 2000
	const SCREENSHOT_TIMEOUT_MS = 30_000
	type PendingPreviewRequest = {
		resolve: (response: any) => void
		timer: ReturnType<typeof setTimeout>
	}
	const pendingPreviewReqs = new Map<string, PendingPreviewRequest>()

	function resolvePendingPreviewRequest(requestId: string, response: any) {
		const pending = pendingPreviewReqs.get(requestId)
		if (!pending) return
		clearTimeout(pending.timer)
		pendingPreviewReqs.delete(requestId)
		pending.resolve(response)
	}

	/** Resolves with the shell's answer, or `undefined` when there is no loaded
	 * preview to ask or it didn't answer in time. */
	function requestFromPreview(
		type: string,
		payload: Record<string, unknown>,
		timeoutMs = PREVIEW_REQUEST_TIMEOUT_MS
	): Promise<any> {
		if (!previewIframe || !previewIframeLoaded) return Promise.resolve(undefined)
		const requestId = randomUUID()
		return new Promise((resolve) => {
			const timer = setTimeout(() => resolvePendingPreviewRequest(requestId, undefined), timeoutMs)
			pendingPreviewReqs.set(requestId, { resolve, timer })
			postToPreview({ type, requestId, ...payload })
		})
	}

	const requestRuntimeLogs: RawAppRuntimeLogRequester = async (limit) => {
		await buildTracker.wait()
		if (editorDestroyed) {
			return {
				entries: undefined,
				buildError: undefined,
				buildPending: false,
				buildLogs: '',
				sdkConsentPending: false
			}
		}
		return {
			entries: await requestPreviewConsoleLogs(limit),
			buildError,
			buildPending: buildTracker.pending,
			buildLogs: logs,
			sdkConsentPending: sdkPrompt !== undefined
		}
	}

	async function requestPreviewConsoleLogs(
		limit: number
	): Promise<RawAppRuntimeLogEntry[] | undefined> {
		const res = await requestFromPreview('getRuntimeLogs', { limit })
		return res ? normalizeRawAppRuntimeLogs(res.logs) : undefined
	}

	/** Rebuilds the element the shell serialized, in an inert document: its scripts
	 * don't run and its resources don't load. `<template>` keeps context-bound tags
	 * (`<td>`, `<li>`) intact but drops `<html>`/`<body>`, which DOMParser keeps. */
	function parsePreviewElement(outerHTML: string, tagName: string): Element | null {
		if (tagName === 'html' || tagName === 'body' || tagName === 'head') {
			const doc = new DOMParser().parseFromString(outerHTML, 'text/html')
			return tagName === 'html' ? doc.documentElement : doc[tagName]
		}
		const template = document.createElement('template')
		template.innerHTML = outerHTML
		return template.content.firstElementChild
	}

	// Live DOM inspection for the session chat. The element is re-read on every call,
	// so the model always sees the current render.
	const requestDomQuery: RawAppDomRequester = async (query: RawAppDomQuery) => {
		await buildTracker.wait()
		if (editorDestroyed) return undefined
		if (buildTracker.pending) return { text: BUILD_PENDING_TEXT }
		if (sdkPrompt) return { text: SDK_CONSENT_PENDING_TEXT }
		if (previewSdkPending) return { text: SDK_STARTING_TEXT }
		if (previewUserPending) return { text: VIEWER_PENDING_TEXT }
		const res = await readPreviewDom(query)
		return res && buildError !== undefined
			? { text: `${buildFailedText(buildError)}\n\n${res.text}` }
			: res
	}

	const readPreviewDom: RawAppDomRequester = async (query: RawAppDomQuery) => {
		const selector = query.selector?.trim()
		const res = await requestFromPreview('domRead', { selector })
		if (!res) return undefined
		if (typeof res.error === 'string') {
			return { text: `Invalid CSS selector "${selector}": ${res.error}` }
		}
		const matchCount: number = res.matchCount ?? 0
		const el =
			typeof res.outerHTML === 'string' ? parsePreviewElement(res.outerHTML, res.tagName) : null
		if (!el) {
			return {
				text: `No element matches selector "${selector}". It may not be rendered yet, or the selector is wrong. Try a broader selector or omit it to read the whole page.`
			}
		}
		// A <script> is source the browser executes, not rendered output; an
		// `.inspector-label` is chrome this inspector injects. The descendant strips
		// below can't reach either when it IS the clone root (querySelectorAll skips
		// the root), so reject such a root here — otherwise a `script` query would
		// serialize the whole compiled bundle and an `.inspector-label` query would
		// return inspector chrome.
		if (el.tagName.toLowerCase() === 'script') {
			return {
				text: `The "${selector}" selector matches a <script> element — source code the browser executes, not rendered output. Omit the selector to read the whole page, or target a rendered element.`
			}
		}
		if (el.classList.contains('inspector-label')) {
			return {
				text: `The "${selector}" selector matches an inspector label — UI chrome injected by the element picker, not part of the app. Target a rendered app element instead.`
			}
		}
		// Strip the inspector's own artifacts so the model never sees them: the
		// label pills it injects into <body>, and the outline classes it adds to
		// app elements (highlights are element outlines, not overlay nodes).
		const clone = el.cloneNode(true) as Element
		// The preview harness appends the compiled app bundle as a <script> under
		// <body>. It is source, not rendered output: serializing it would let
		// search_dom match strings that exist only in source and pollute / truncate
		// read_dom's line window with bundle JS. Drop every script from the clone.
		clone.querySelectorAll('script').forEach((n) => n.remove())
		clone.querySelectorAll('.inspector-label').forEach((n) => n.remove())
		// The outline classes sit on the selected element itself (the clone root),
		// not only its descendants — querySelectorAll skips the root, so strip it too.
		clone.classList.remove('inspector-hover', 'inspector-picked')
		clone
			.querySelectorAll('.inspector-hover, .inspector-picked')
			.forEach((n) => n.classList.remove('inspector-hover', 'inspector-picked'))
		const text = await runDomQueryOnHtml(clone.outerHTML, query, {
			selector: selector ?? 'body',
			tagName: el.tagName.toLowerCase(),
			matchCount
		})
		return { text }
	}

	// What the preview outlines as selected: the session's chips when a session
	// drives the inspector, else this editor's single pick.
	const previewSelectors = $derived.by(() =>
		onInspectorSelect ? selectedDomSelectors : inspectorElement ? [inspectorElement.path] : []
	)

	// ---- Inline "prompt this element" mini-composer ----
	// Anchored over the most-recently selected element in the live preview. It's a
	// host overlay (position: fixed in the top document) computed from the element's
	// rect inside the preview iframe, repositioned as the preview scrolls.
	let inlinePromptDismissed = $state(false)
	let inlinePromptPos = $state<{ x: number; y: number } | undefined>(undefined)
	let inlinePromptLabel = $state('')
	// Outside a session there is no chat to take the pick: the prompt opens a new session
	// instead, carrying the element as its chip.
	const inlinePrompt: ((selector: string, prompt: string) => void | Promise<boolean>) | undefined =
		$derived(
			onInlinePrompt ?? (!onInspectorSelect && sessionOpen ? sendPickToNewSession : undefined)
		)
	const inlinePromptSelector = $derived(
		inlinePrompt && previewSelectors.length > 0
			? previewSelectors[previewSelectors.length - 1]
			: undefined
	)

	async function sendPickToNewSession(selector: string, prompt: string) {
		const el = inspectorElement
		if (!sessionOpen || !el) return false
		try {
			await openSourceInSession(sessionOpen, {
				seedPrompt: prompt,
				autoSend: true,
				seedPick: createAppDomSelectorElement({
					selector,
					appPath: sessionOpen.target.path,
					tagName: el.tagName,
					id: el.id,
					className: el.className
				})
			})
			return true
		} catch (e) {
			sendUserToast(e instanceof Error ? e.message : String(e), true)
			return false
		}
	}

	function shortElementLabel(el: { tagName: string; id: string; className: string }): string {
		const tag = el.tagName.toLowerCase()
		const id = el.id ? `#${el.id}` : ''
		const cls = el.className
			.trim()
			.split(/\s+/)
			.filter((c) => c && !c.startsWith('inspector-'))[0]
		return `${tag}${id}${cls ? `.${cls}` : ''}`
	}

	// Scrolls ask faster than the shell answers; only the latest answer is applied.
	let inlinePromptPosSeq = 0
	async function updateInlinePromptPos() {
		const seq = ++inlinePromptPosSeq
		const sel = inlinePromptSelector
		if (!sel || !previewIframe || !previewIframeLoaded || inlinePromptDismissed) {
			inlinePromptPos = undefined
			return
		}
		const el = await requestFromPreview('elementRect', { selector: sel })
		if (seq !== inlinePromptPosSeq || !previewIframe) return
		if (!el?.rect) {
			inlinePromptPos = undefined
			return
		}
		const r = el.rect
		const ir = previewIframe.getBoundingClientRect()
		// Hide while the element is scrolled outside the preview's visible area.
		if (r.bottom < 0 || r.top > ir.height || r.right < 0 || r.left > ir.width) {
			inlinePromptPos = undefined
			return
		}
		const inputW = 260
		const inputH = 42
		// The harness draws the element's name+size pill ~20px above its top edge;
		// clear it so the input sits above the label rather than covering it.
		const labelGutter = 16
		let top = ir.top + r.top - inputH - labelGutter
		// No room above → drop it just below the element's top edge instead (the
		// label is above the element, so this still doesn't cover it).
		if (top < ir.top + 4) top = ir.top + Math.max(r.top, 0) + 4
		// Anchored to the element's top-left edge (aligned with the name+size pill),
		// clamped to the viewport.
		let left = ir.left + r.left
		left = Math.max(4, Math.min(left, window.innerWidth - inputW - 4))
		inlinePromptPos = { x: left, y: top }
		inlinePromptLabel = shortElementLabel(el)
	}

	// Reset the dismissed flag whenever the anchored element changes.
	$effect(() => {
		inlinePromptSelector
		untrack(() => {
			inlinePromptDismissed = false
		})
	})

	$effect(() => {
		// Recompute on selection change, preview (re)load, or dismiss; and keep the
		// overlay pinned as the host scrolls/resizes. The preview's own scrolls arrive
		// as `previewScroll` messages.
		inlinePromptSelector
		previewSelectors
		previewIframeLoaded
		inlinePromptDismissed
		updateInlinePromptPos()
		if (!previewIframe || !previewIframeLoaded) return
		const onScroll = () => updateInlinePromptPos()
		window.addEventListener('scroll', onScroll, true)
		window.addEventListener('resize', onScroll)
		return () => {
			window.removeEventListener('scroll', onScroll, true)
			window.removeEventListener('resize', onScroll)
		}
	})

	const getRuns: RawAppRunsProvider = () => {
		const out: RawAppRunSummary[] = []
		for (const id of jobs) {
			const j = jobsById[id]
			if (!j) continue
			const run: RawAppRunSummary = {
				job_id: j.job ?? id,
				component: j.component,
				status: j.result !== undefined || j.duration_ms !== undefined ? 'completed' : 'running'
			}
			if (j.created_at !== undefined) run.created_at = j.created_at
			if (j.started_at !== undefined) run.started_at = j.started_at
			if (j.duration_ms !== undefined) run.duration_ms = j.duration_ms
			out.push(run)
		}
		return out.reverse()
	}

	// Capture the live preview as a PNG data URL, taken by the shell with
	// modern-screenshot: there is no native element-screenshot API, so it
	// reconstructs the DOM into an SVG foreignObject, and a WebGL canvas is only
	// captured when its context was created with preserveDrawingBuffer.
	const captureScreenshot: RawAppScreenshotRequester = async (target) => {
		await buildTracker.wait()
		if (editorDestroyed) throw new Error('The app preview was closed')
		if (buildTracker.pending) throw new Error(BUILD_PENDING_TEXT)
		if (sdkPrompt) throw new Error(SDK_CONSENT_PENDING_TEXT)
		if (previewSdkPending) throw new Error(SDK_STARTING_TEXT)
		if (previewUserPending) throw new Error(VIEWER_PENDING_TEXT)
		if (buildError !== undefined) throw new Error(buildFailedText(buildError))
		const root = await requestFromPreview('elementRect', { selector: 'html' })
		if (!root?.rect) throw new Error('App preview is not ready')
		// Collapsing the preview leaves the iframe mounted and populated at zero
		// width, which then fails inside the rasteriser as an opaque decode error.
		// Name the cause so the agent can act on it. Height can be 0 on a live app
		// whose content is all fixed or absolute.
		if (!root.rect.width) {
			throw new Error(
				'The app preview is collapsed, so there is nothing to capture. Ask the user to expand the preview panel, then try again.'
			)
		}
		// The shell scales the captured rect by CAPTURE_FIT. maximumCanvasSize is the
		// belt over that math: an unbounded canvas can freeze the tab.
		const res = await requestFromPreview(
			'screenshot',
			{
				target,
				fit: CAPTURE_FIT,
				options: { backgroundColor: '#ffffff', maximumCanvasSize: MAX_IMAGE_EDGE }
			},
			SCREENSHOT_TIMEOUT_MS
		)
		if (!res) throw new Error('The app preview did not return a screenshot')
		if (typeof res.error === 'string') throw new Error(res.error)
		if (typeof res.dataUrl !== 'string') throw new Error('The app preview returned no image')
		// A shell older than targeting ignores `target` and reports no rect.
		if (!res.rect && (target?.selector || target?.region || target?.fullPage)) {
			throw new Error(
				'This app preview cannot capture a selector, region or full page yet. Call take_screenshot without them.'
			)
		}
		return {
			dataUrl: res.dataUrl,
			rect: res.rect,
			page: res.page,
			scale: res.scale,
			matchCount: res.matchCount
		}
	}

	onMount(() => {
		onRuntimeLogRequester?.(requestRuntimeLogs)
		onRunsProvider?.(getRuns)
		onDomRequester?.(requestDomQuery)
		onScreenshotRequester?.(captureScreenshot)
		return () => {
			onRuntimeLogRequester?.(undefined)
			onRunsProvider?.(undefined)
			onDomRequester?.(undefined)
			onScreenshotRequester?.(undefined)
			for (const requestId of Array.from(pendingPreviewReqs.keys()))
				resolvePendingPreviewRequest(requestId, undefined)
			editorDestroyed = true
			buildTracker.release()
		}
	})

	let darkMode: boolean = $state(false)
	// Mirrors the `github-dark` class (the runtime source of truth); the
	// DarkModeObserver below must keep it in sync or it goes stale.
	let darkVariant: DarkModeVariant = $state(getAppliedDarkModeVariant())
	// Read the DOM classes, not reactive state, so the src stays constant after
	// mount: a reactive src would reload the iframe on every theme toggle. Live
	// theme changes travel through postMessage instead (see the $effect below).
	function uiBuilderIframeSrc(): string {
		const params = new URLSearchParams({
			dark: String(document.documentElement.classList.contains('dark')),
			variant: getAppliedDarkModeVariant()
		})
		// `workspace` lets the in-browser npm installer reach /api/w/<ws>/npm_proxy so
		// package installs honour the instance's .npmrc instead of the public registry.
		if (opWorkspace) params.set('workspace', opWorkspace)
		return `/ui_builder/index.html?${params}`
	}
	$effect(() => {
		iframe?.addEventListener('load', () => {
			iframeFiles = undefined
			iframeLoaded = true
		})
	})
	function onPreviewShellReady() {
		previewIframeLoaded = true
		previewShellBuild = undefined
		previewClearsToSkip = 0
		// Replay the last build so the preview repopulates without
		// waiting for the user to trigger another bundle.
		if (lastBuild) {
			feedPreviewIframe(lastBuild)
		}
	}
	$effect(() => {
		const el = previewIframe
		if (!el) return
		// A new frame (sandbox isolation toggled) starts unloaded, port-less.
		untrack(() => {
			previewIframeLoaded = false
			previewPort = undefined
		})
		// A sandboxed shell is ready on its handshake, not on `load`.
		el.addEventListener('load', () => {
			if (!sandboxed) onPreviewShellReady()
		})
	})
	$effect(() => {
		// Push dark mode to both children. The UI Builder iframe and the
		// preview iframe each listen for `setDarkMode` separately.
		if (iframe && iframeLoaded) {
			iframe.contentWindow?.postMessage(
				{ type: 'setDarkMode', dark: darkMode, variant: darkVariant },
				window.location.origin
			)
		}
		if (previewIframeLoaded) {
			postToPreview({ type: 'setDarkMode', dark: darkMode, variant: darkVariant })
		}
		postToExternalPreview({ type: 'setDarkMode', dark: darkMode, variant: darkVariant })
	})
	$effect(() => {
		// Match VS Code's editor font size to Windmill's text-xs.
		if (iframe && iframeLoaded) {
			iframe.contentWindow?.postMessage(
				{ type: 'setFontSize', px: editorFontSize.regular },
				window.location.origin
			)
		}
	})
	$effect(() => {
		// Push the chat's DOM-selector chips into the preview (source of truth):
		// the harness renders one highlight per selector. Re-posts on every
		// selection change and on preview (re)load.
		const selectors = previewSelectors
		if (previewIframeLoaded) {
			postToPreview({ type: 'inspectorSetSelection', selectors: [...selectors] })
		}
	})
	$effect(() => {
		// populateFiles must track file entries so in-place AI edits trigger synchronization.
		iframe && iframeLoaded && files && populateFiles()
	})
	$effect(() => {
		iframe && iframeLoaded && runnables && populateRunnables()
	})
	$effect(() => {
		// Re-push the shared UI whenever the iframe (re)loads or the
		// fetched files change. We gate on `sharedUiLoaded` so the empty
		// initial state isn't sent before the API call resolves.
		if (iframe && iframeLoaded && sharedUiLoaded) {
			// Touch the version so reassignments after a refresh re-fire this.
			void sharedUiVersion
			untrack(() => setSharedUiInIframe())
		}
	})

	function clearInspectorSelection() {
		inspectorElement = undefined
		// Inspector lives in the preview iframe, so clear its overlay there.
		postToPreview({ type: 'inspectorClear' })
	}

	// Folders aren't selectable in the tree, so this only ever gets files — except
	// for '' when the last file is deleted, where the tab cleanup picks the
	// fallback selection instead. The trailing-slash guard keeps that true if a
	// future `FileExplorer` caller feeds folder paths back in.
	function handleSelectPath(path: string) {
		if (!path || path.endsWith('/')) return
		select({ kind: 'file', path }, { focus: true })
	}

	// Track previous values for change detection
	let prevSelectedRunnable: string | undefined = undefined
	let prevSelectedDocument: string | undefined = undefined

	// Clear inspector when selection changes
	$effect(() => {
		if (selectedRunnable !== prevSelectedRunnable || selectedDocument !== prevSelectedDocument) {
			// Only clear if we're actually switching to something different
			if (prevSelectedRunnable !== undefined || prevSelectedDocument !== undefined) {
				clearInspectorSelection()
			}
			prevSelectedRunnable = selectedRunnable
			prevSelectedDocument = selectedDocument
		}
	})

	// Drop tabs whose file/runnable no longer exists. Enumerate the keys: reading
	// only the `$state` proxy misses a `delete runnables[id]`, which is exactly
	// how a runnable disappears from the sidebar.
	$effect(() => {
		void Object.keys(files ?? {})
		void Object.keys(runnables ?? {})
		untrack(() => {
			const runnablesSet = runnables ?? {}
			const stale = tabs.filter((t) => {
				if (t.id.startsWith(FILE_PREFIX)) {
					return !isOpenableDocument(t.id.slice(FILE_PREFIX.length))
				}
				if (t.id.startsWith(RUNNABLE_PREFIX)) {
					const k = t.id.slice(RUNNABLE_PREFIX.length)
					return runnablesSet[k] === undefined
				}
				return false
			})
			for (const t of stale) closeTab(t.id)
		})
	})

	function handleUndo() {
		// Create a snapshot if we're at the latest position with pending changes
		if (historyManager.needsSnapshotBeforeNav) {
			historyManager.manualSnapshot(files ?? {}, runnables, summary, data)
		}

		const entry = historyManager.undo()
		if (entry) {
			applyEntry(entry)
		}
	}

	function handleRedo() {
		const entry = historyManager.redo()
		if (entry) {
			applyEntry(entry)
		}
	}

	function handleHistorySelect(id: number) {
		// Save current state temporarily (not as a snapshot) when navigating to history
		// Only if we're currently at the "current" state (not already viewing history)
		if (historyManager.selectedEntryId === undefined) {
			historyManager.saveTemporaryCurrentState(files ?? {}, runnables, summary, data)
		}

		const entry = historyManager.selectEntry(id)
		if (entry) {
			applyEntry(entry)
		}
	}

	function applyEntry(entry: {
		files: Record<string, string>
		runnables: Record<string, Runnable>
		summary: string
		data: RawAppData
	}) {
		try {
			iframeFiles = undefined
			files = structuredClone($state.snapshot(entry.files))
			runnables = structuredClone($state.snapshot(entry.runnables))
			summary = entry.summary
			replaceData(structuredClone($state.snapshot(entry.data)))

			populateRunnables()
		} catch (error) {
			console.error('Failed to apply entry:', error)
			sendUserToast('Failed to apply entry: ' + (error as Error).message, true)
		}
	}

	function disableInspector() {
		// Picking an element auto-clears `inspectorEnabled`, so Escape after a
		// pick gets here with hover already off but the green selection still
		// up. In a session the chat's DOM chips are the source of truth for the
		// selection (highlights + the inline prompt), so a chip-only selection
		// (picking already toggled off) must still be dismissable. Bail only
		// when there is genuinely nothing to dismiss.
		if (!inspectorEnabled && !inspectorElement && previewSelectors.length === 0) return
		inspectorEnabled = false
		// `inspectorDisable` only stops hover/click; the green "selected"
		// overlay from a prior pick persists until we explicitly clear it.
		// Escape should reset both, so the iframe goes back to its idle look.
		postToPreview({ type: 'inspectorDisable' })
		postToPreview({ type: 'inspectorClear' })
		inspectorElement = undefined
		// Session mode: clear the chips too. Emptying the selection hides the
		// inline prompt (it's driven by the chips) and drops the highlights (the
		// push effect re-posts the now-empty set) — otherwise the overlays clear
		// but the chips + inline prompt stay stranded.
		onInspectorClearAll?.()
		inlinePromptDismissed = true
	}

	// Escape exits inspect mode. We listen in the capture phase because a global
	// handler swallows Escape before it bubbles to <svelte:window>. The preview
	// iframe (separate document) is covered by its own listener on load.
	const hostActive = overlayHostActive()
	$effect(() => {
		const onEscapeCapture = (e: KeyboardEvent) => {
			if (
				hostActive() &&
				e.key === 'Escape' &&
				(inspectorEnabled || inspectorElement || previewSelectors.length > 0)
			) {
				disableInspector()
				e.stopImmediatePropagation()
				e.preventDefault()
			}
		}
		window.addEventListener('keydown', onEscapeCapture, true)
		return () => window.removeEventListener('keydown', onEscapeCapture, true)
	})

	// Force an immediate flush. No toast — the AutosaveIndicator narrates the
	// result, and `flush` never rejects (postSave routes errors to the failures map).
	function flushDraft() {
		if (!opWorkspace || !liveEditorDraftStoragePath) return
		void UserDraftDbSyncer.flush({
			workspace: opWorkspace,
			itemKind: 'raw_app',
			path: liveEditorDraftStoragePath
		})
	}

	// The VS Code workbench iframe's keydowns don't bubble out, so the window
	// handler can't see Ctrl/Cmd+S while editing code. Attach a capture listener
	// inside the iframe per load (it dies with the iframe, so no leak). No
	// preventDefault: VS Code's own save still runs; we just flush alongside it.
	function attachIframeSaveShortcut() {
		const win = iframe?.contentWindow
		if (!win) return
		win.addEventListener(
			'keydown',
			(e: KeyboardEvent) => {
				lastUserInputAt = Date.now()
				if ((e.ctrlKey || e.metaKey) && !e.shiftKey && (e.key === 's' || e.key === 'S')) {
					flushDraft()
				}
			},
			true
		)
	}

	// The UI Builder has no flush message: it reports the end of a typing burst up to 500ms after
	// the last keystroke, so a caller about to close this editor waits out that report.
	const UI_BUILDER_QUIET_MS = 700
	onDestroy(
		registerPendingEditor({
			flushPendingChanges: () => {},
			settle: async () => {
				let wait = lastUserInputAt + UI_BUILDER_QUIET_MS - Date.now()
				while (iframe && wait > 0) {
					await new Promise((r) => setTimeout(r, wait))
					wait = lastUserInputAt + UI_BUILDER_QUIET_MS - Date.now()
				}
			}
		})
	)

	// Monaco swallows Ctrl/Cmd+S in inline editors; Editor/SimpleEditor
	// re-broadcast it as `wm-monaco-save-shortcut` (untyped, hence manual listener).
	$effect(() => {
		const onSaveShortcut = () => hostActive() && flushDraft()
		window.addEventListener('wm-monaco-save-shortcut', onSaveShortcut)
		return () => window.removeEventListener('wm-monaco-save-shortcut', onSaveShortcut)
	})

	function handleKeydown(e: KeyboardEvent) {
		// Ctrl/Cmd + S — catch this BEFORE the input/Monaco guard below so
		// the shortcut fires regardless of focus.
		if ((e.ctrlKey || e.metaKey) && !e.shiftKey && (e.key === 's' || e.key === 'S')) {
			e.preventDefault()
			flushDraft()
			return
		}

		// Skip when typing in an input, textarea, or Monaco editor.
		const classes = (e.target as HTMLElement | null)?.className
		if (
			(typeof classes === 'string' && classes.includes('inputarea')) ||
			['INPUT', 'TEXTAREA'].includes(document.activeElement?.tagName ?? '')
		) {
			return
		}

		// Ctrl/Cmd + Shift + H for manual snapshot
		if ((e.ctrlKey || e.metaKey) && e.shiftKey && e.key === 'H') {
			e.preventDefault()
			historyManager.manualSnapshot(files ?? {}, runnables, summary, data)
			return
		}

		// Ctrl/Cmd + B toggles the file sidebar
		if ((e.ctrlKey || e.metaKey) && !e.shiftKey && e.key === 'b') {
			e.preventDefault()
			sidebarCollapsed.val = !sidebarCollapsed.val
		}
	}
</script>

<svelte:window onmessage={listener} onpagehide={closeExternalPreview} />
<HostWindow onkeydown={handleKeydown} />
<DarkModeObserver
	bind:darkMode
	on:change={() => {
		darkVariant = getAppliedDarkModeVariant()
	}}
/>

<RawAppBackgroundRunner
	workspace={opWorkspace ?? ''}
	editor
	iframe={previewIframe}
	bind:jobs
	bind:jobsById
	{runnables}
	{path}
	{previewOnBehalfOf}
	gateJobIds={sandboxed}
	extraSourceWindow={() => externalPreviewWindow}
	{waitToRun}
/>
<div
	bind:clientWidth={rootWidth}
	onkeydowncapture={() => (lastUserInputAt = Date.now())}
	onpointerdowncapture={() => (lastUserInputAt = Date.now())}
	class="max-h-full overflow-hidden h-full min-h-0 flex flex-col"
>
	<RawAppEditorHeader
		bind:this={header}
		bind:jobs
		bind:jobsById
		bind:savedApp
		bind:summary
		bind:pendingDraftPath
		bind:pendingDraftSettings
		{version}
		{onTakeLatest}
		{draftBaseVersion}
		{onRestore}
		onSavedNewAppPath={(newAppPath) => {
			if (opWorkspace && $userStore?.email) {
				movePreviewSdkConsent($userStore.email, opWorkspace, path, newAppPath)
			}
			onSavedNewAppPath?.(newAppPath)
		}}
		bind:policy
		{diffDrawer}
		{newApp}
		{newPath}
		{labels}
		{icon}
		appPath={path}
		{sessionOpen}
		{liveEditorDraftStoragePath}
		{autosaveWorkspace}
		{autosavePath}
		{files}
		{data}
		{runnables}
		{getBundle}
		{onNavigate}
		{onDeploy}
		{onDetails}
		{detailsHref}
		{onOpenFork}
		{onResetToDeployed}
		{loadedFromDraft}
		{othersDraftsCount}
		{onOpenOthersDrafts}
		canUndo={historyManager.canUndo}
		canRedo={historyManager.canRedo}
		onUndo={handleUndo}
		onRedo={handleRedo}
		onOpenYamlEditor={() => yamlEditorDrawer?.openDrawer()}
		sidebarCollapsed={sidebarCollapsed.val}
		onToggleSidebar={() => (sidebarCollapsed.val = !sidebarCollapsed.val)}
		{condensedHeader}
		{ownsPageHeader}
	/>

	<RawAppYamlEditor
		bind:drawer={yamlEditorDrawer}
		{summary}
		{files}
		{runnables}
		{data}
		onApply={handleYamlApply}
	/>

	<div bind:clientWidth={splitContainerWidth} class="grow min-h-0 flex flex-col">
		<Splitpanes id="o2" class="grow min-h-0 border-t">
			{#if !sidebarCollapsed.val}
				<Pane
					bind:size={() => sidebarPanelSize, (v) => (rawSidebarSize = v)}
					minSize={sidebarMinPercent}
					class="h-full overflow-y-auto relative"
				>
					<RawAppSidebar
						bind:files
						onSelectPath={handleSelectPath}
						onSelectRunnable={(key) => select({ kind: 'runnable', key })}
						onDeleteRunnable={deleteRunnable}
						{selectedRunnable}
						{selectedDocument}
						dataTableRefs={dataTableRefsObjects}
						onDataTableRefsChange={(newRefs) => {
							data.tables = newRefs.map(formatDataTableRef)
						}}
						defaultDatatable={data.datatable}
						defaultSchema={data.schema}
						onDefaultChange={(datatable, schema) => {
							data.datatable = datatable
							data.schema = schema
							// Also sync to aiChatManager
							aiChatManager.datatableCreationPolicy = {
								...aiChatManager.datatableCreationPolicy,
								datatable,
								schema
							}
						}}
						datatableRoles={data.roles}
						onDatatableRolesChange={(roles, roleChanged) => {
							// The default schema was picked among what the previous role reaches: after the
							// user moves the app's default data table to another role, it is picked again.
							const dt = data.datatable
							const schemaStale = dt !== undefined && roleChanged.has(dt)
							data.roles = roles
							if (schemaStale) data.schema = undefined
							aiChatManager.datatableCreationPolicy = {
								...aiChatManager.datatableCreationPolicy,
								roles,
								...(schemaStale && { schema: undefined })
							}
						}}
						{runnables}
						{modules}
						{historyManager}
						historySelectedId={historyManager.selectedEntryId}
						onHistorySelect={handleHistorySelect}
						onHistorySelectCurrent={() => {
							// Restore the temporary current state if it exists
							const tempState = historyManager.getAndClearTemporaryState()
							if (tempState) {
								applyEntry(tempState)
							}
							// Clear selection to indicate we're at current state
							historyManager.clearSelection()
						}}
						onManualSnapshot={() => {
							historyManager.manualSnapshot(files ?? {}, runnables, summary, data, true)
						}}
					></RawAppSidebar>
				</Pane>
			{/if}
			<Pane>
				<!--
				Per-pane tab bars (VS Code-style). Each pane carries its own
				DraggableTabs instance so the splitter goes floor-to-ceiling
				through tabs AND content in split mode. In single mode both
				bars mirror the FULL tab list — whichever pane is visible
				keeps every tab accessible, fixing the bug where activating
				Preview previously hid every tab.
			-->
				<div
					bind:clientWidth={editorAreaWidth}
					class="h-full w-full min-h-0 {splitWithPreview && activeTabKind !== 'preview'
						? 'tabs-content-split'
						: 'tabs-content-single'}"
				>
					<Splitpanes>
						<Pane bind:size={() => paneALeftSize, (v) => rememberPaneDrag(v)} minSize={0}>
							<div class="flex flex-col h-full w-full min-h-0">
								<DraggableTabs
									tabs={leftPaneTabs}
									activeId={activeTabId}
									onSelect={(id) => activateTab(id, { focus: true })}
									onClose={(id) => closeTab(id)}
									onReorder={(next) => reorderTabs(next)}
								>
									{#snippet trailing()}
										<div class="flex items-center gap-1 px-2">
											<Button
												variant="subtle"
												unifiedSize="sm"
												iconOnly
												startIcon={{ icon: Columns2 }}
												selected={splitWithPreview}
												title={splitWithPreview
													? 'Move preview back into a tab'
													: 'Pin preview to the right'}
												aria-label="Toggle split with preview"
												aria-pressed={splitWithPreview}
												onClick={toggleSplit}
											/>
										</div>
									{/snippet}
								</DraggableTabs>
								<div class="flex-1 min-h-0 relative">
									<!--
									Keep the UI Builder iframe mounted at a real (non-zero) size even
									when it isn't the active tab: a hidden 0×0 mount crashes the VS
									Code workbench's layout ("Unable to figure out browser width and
									height") and wedges it on "Loading editor" with no recovery. While
									inactive we size it to the editor area's width and hide it with
									`visibility` (not `display`), so Monaco boots correctly and
									revealing a file is an instant unhide.
									-->
									<div
										class="absolute inset-0"
										style={showSource
											? ''
											: `right: auto; width: ${editorAreaWidth || 800}px; visibility: hidden; pointer-events: none;`}
									>
										{#if iframeShouldMount}
											<iframe
												bind:this={iframe}
												title="UI builder"
												src={uiBuilderIframeSrc()}
												class="w-full h-full block"
												onload={attachIframeSaveShortcut}
											></iframe>
										{/if}
									</div>
									<div class="absolute inset-0" style="display: {showRunnable ? 'block' : 'none'}">
										<!-- svelte-ignore a11y_no_static_element_interactions -->
										<div class="flex h-full w-full">
											{#if selectedRunnable !== undefined}
												<RawAppInlineScriptsPanel
													appPath={path}
													{previewOnBehalfOf}
													{selectedRunnable}
													bind:runnables
													onSelectionChange={(selection) => {
														if (selection === null) {
															codeSelection = undefined
														} else if (selectedRunnable) {
															codeSelection = {
																type: 'app_code_selection',
																source: selectedRunnable,
																sourceType: 'backend',
																title: `${selectedRunnable}:L${selection.startLine}-L${selection.endLine}`,
																content: selection.content,
																startLine: selection.startLine,
																endLine: selection.endLine,
																startColumn: selection.startColumn,
																endColumn: selection.endColumn
															}
														}
													}}
												/>
											{/if}
										</div>
									</div>
								</div>
							</div>
						</Pane>
						<Pane bind:size={() => paneBRightSize, (v) => rememberPaneDrag(100 - v)} minSize={0}>
							<div class="flex flex-col h-full w-full min-h-0 relative">
								<DraggableTabs
									tabs={rightPaneTabs}
									activeId={rightPaneActiveId}
									onSelect={(id) => activateTab(id, { focus: true })}
									onClose={(id) => closeTab(id)}
									onReorder={(next) => reorderTabs(next)}
								>
									{#snippet trailing()}
										<div class="flex items-center gap-1 px-2">
											{#if rolldownAvailable}
												<Button
													variant="subtle"
													unifiedSize="sm"
													title="Switch bundler"
													onClick={() => {
														const next = bundlerType === 'esbuild' ? 'rolldown' : 'esbuild'
														bundlerType = next
														iframe?.contentWindow?.postMessage(
															{ type: 'setBundlerType', bundlerType: next },
															window.location.origin
														)
													}}
												>
													{bundlerType}
												</Button>
											{/if}
											{#if aiInfo && !aiInfo.workspaceDisabled}
												<Button
													variant="subtle"
													unifiedSize="sm"
													iconOnly
													startIcon={{ icon: MousePointerSquareDashed }}
													selected={inspectorEnabled}
													title={inspectorEnabled
														? 'Click to disable element inspector'
														: 'Click to enable element inspector'}
													aria-label="Toggle element inspector"
													aria-pressed={inspectorEnabled}
													onClick={() => {
														if (inspectorEnabled) {
															// Turning off is a full exit: stop picking and clear the
															// selection + inline prompt (mirrors Escape).
															disableInspector()
														} else {
															inspectorEnabled = true
															postToPreview({ type: 'inspectorEnable' })
														}
													}}
												/>
											{/if}
											<Button
												variant="subtle"
												unifiedSize="sm"
												iconOnly
												startIcon={{ icon: RefreshCw }}
												title="Replay the last build into the preview"
												aria-label="Rebuild"
												onClick={() => {
													// Retries a viewer lookup that failed; the hold replays the build once it answers.
													operatingUser.forgetFailures()
													if (lastBuild) {
														feedPreviewIframe(lastBuild)
													}
												}}
											/>
											<Button
												variant="subtle"
												unifiedSize="sm"
												iconOnly
												startIcon={{ icon: SquareArrowOutUpRight }}
												title="Open preview in a separate window"
												aria-label="Open preview in a separate window"
												onClick={openExternalPreview}
											/>
											<Button
												variant="subtle"
												unifiedSize="sm"
												iconOnly
												startIcon={{ icon: Columns2 }}
												selected={splitWithPreview}
												title={splitWithPreview
													? 'Move preview back into a tab'
													: 'Pin preview to the right'}
												aria-label="Toggle split with preview"
												aria-pressed={splitWithPreview}
												onClick={toggleSplit}
											/>
										</div>
									{/snippet}
								</DraggableTabs>
								<!-- Not mounted before the shell is: a src-less iframe fires `load`
								     for about:blank, which would mark the preview ready. Keyed so
								     toggling isolation builds a new frame: a frame's sandbox flags
								     only apply to its next navigation. -->
								{#if previewShellUrl}
									{#key sandboxed}
										<iframe
											bind:this={previewIframe}
											title="App preview"
											src={previewShellUrl}
											sandbox={sandboxed ? RAW_APP_SANDBOX_FLAGS : undefined}
											allow="clipboard-read; clipboard-write; fullscreen"
											referrerpolicy={sandboxed ? 'no-referrer' : undefined}
											class="w-full flex-1 block"
										></iframe>
									{/key}
								{/if}
								{#if sdkPrompt}
									<!-- top-10 leaves the tab bar usable. -->
									<div class="absolute top-10 inset-x-0 bottom-0 z-30 bg-surface overflow-auto">
										{#if sdkPrompt.declined}
											<div class="px-4 mt-20 max-w-xl mx-auto flex flex-col items-start gap-4">
												<p class="text-sm text-secondary">
													The preview is blocked until you grant the permissions this app declares.
												</p>
												<Button
													variant="default"
													unifiedSize="md"
													onclick={() => sdkPrompt && (sdkPrompt.declined = false)}
												>
													Review permissions
												</Button>
											</div>
										{:else}
											<RawAppSdkConsent
												scopes={sdkPrompt.scopes}
												declineLabel="Decline"
												onContinue={onSdkConsentContinue}
												onDecline={() => sdkPrompt && (sdkPrompt.declined = true)}
											/>
										{/if}
									</div>
								{:else if buildError}
									<!-- top-12 clears the tab bar; `before:bg-surface` backs the
									     Alert's translucent red; `isolate` pins the pseudo's stacking context. -->
									<div class="absolute top-12 left-2 right-2 z-20 isolate" role="alert">
										<Alert
											type="error"
											title="Build failed"
											class="relative before:absolute before:inset-0 before:-z-10 before:rounded-md before:bg-surface before:content-['']"
										>
											<pre class="overflow-auto whitespace-pre-wrap text-xs max-h-60"
												>{buildError}</pre
											>
										</Alert>
									</div>
								{:else if runtimeError}
									<div class="absolute top-12 left-2 right-2 z-20 isolate" role="alert">
										<Alert
											type="error"
											title="Runtime error"
											class="relative before:absolute before:inset-0 before:-z-10 before:rounded-md before:bg-surface before:content-['']"
										>
											<pre class="overflow-auto whitespace-pre-wrap text-xs max-h-60"
												>{runtimeError}</pre
											>
										</Alert>
									</div>
								{:else if emptyRender}
									<div class="absolute top-12 left-2 right-2 z-20 isolate" role="alert">
										<Alert
											type="error"
											title="Nothing was mounted"
											class="relative before:absolute before:inset-0 before:-z-10 before:rounded-md before:bg-surface before:content-['']"
										>
											<span class="text-xs">
												The build succeeded but nothing mounted into <code>#root</code>. Add a mount
												call to <code>{mountHint.entrypoint}</code>:
												<code class="block mt-1 whitespace-pre-wrap break-all"
													>{mountHint.call}</code
												>
											</span>
										</Alert>
									</div>
								{/if}
								{#if logs}
									<div
										class="absolute right-0 bottom-0 z-20 max-w-[500px] w-full flex flex-col text-xs p-1 border border-border-light rounded-tl-md bg-surface text-primary {logsCollapsed
											? 'h-6'
											: 'max-h-60 h-full'}"
									>
										<button
											class="cursor-pointer flex items-center gap-2 w-full text-xs font-normal text-secondary -mt-0.5 px-2 text-left"
											onclick={() => (logsCollapsed = !logsCollapsed)}
										>
											Logs
											<ChevronDown
												size={12}
												class="transition duration-200"
												style="transform: {logsCollapsed ? 'rotate(180deg)' : 'rotate(0deg)'}"
											/>
											<span class="text-secondary">({logs.split('\n').length})</span>
										</button>
										<div bind:this={logsDiv} class="logs-scroll grow w-full overflow-auto">
											{#if !logsCollapsed}
												<pre>{logs}</pre>
											{/if}
										</div>
									</div>
								{/if}
							</div>
						</Pane>
					</Splitpanes>
				</div>
			</Pane>
		</Splitpanes>
	</div>
</div>

{#if inlinePromptPos && inlinePromptSelector && inlinePrompt}
	<!-- Key on the selector so selecting a different element remounts the input
	     (fresh value + autofocus); repositioning on scroll keeps the same key so
	     it never steals focus mid-scroll. -->
	{#key inlinePromptSelector}
		<InlinePrompt
			position={inlinePromptPos}
			ariaLabel="Prompt about the selected element"
			label={onInlinePrompt ? inlinePromptLabel : undefined}
			onSend={async (prompt) => {
				if ((await inlinePrompt?.(inlinePromptSelector!, prompt)) === false) return false
				inlinePromptDismissed = true
			}}
			onClose={() => (inlinePromptDismissed = true)}
		/>
	{/key}
{/if}

<style>
	/* Remove the splitter from the inner content-area Splitpanes when we're
	   not actually in split-with-preview mode (one pane is at 0%). The user
	   uses the explicit Split toggle in the tab bar to flip modes; a
	   visible-but-non-functional drag handle would be confusing. We use
	   `display: none` rather than `width: 0` because svelte-splitpanes' own
	   splitter-width rule otherwise wins and leaves a 1px sliver beside the
	   preview content. */
	:global(.tabs-content-single .splitpanes__splitter) {
		display: none;
	}

	/* Logs overlay scrollbar — small, themed, matching the previous in-iframe
	   panel's look. */
	.logs-scroll::-webkit-scrollbar {
		width: 8px;
		height: 8px;
	}
	.logs-scroll::-webkit-scrollbar-track {
		background: rgb(var(--color-surface-sunken));
	}
	.logs-scroll::-webkit-scrollbar-thumb {
		background: rgb(var(--color-surface-secondary));
		border-radius: 4px;
	}
	.logs-scroll::-webkit-scrollbar-thumb:hover {
		background: rgb(var(--color-border-light));
	}
</style>
