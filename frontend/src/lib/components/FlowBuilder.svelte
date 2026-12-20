<script lang="ts">
	import HostWindow from '$lib/components/common/HostWindow.svelte'
	import { overlayHostActive, overlayStack } from '$lib/components/common/overlayHost.svelte'
	import DeployOnBehalfOfDialog from '$lib/components/itemSettings/DeployOnBehalfOfDialog.svelte'
	import { deployAsksOnBehalfOf } from '$lib/components/itemSettings/onBehalfOf'
	import { movesToAnotherOwner } from '$lib/components/itemSettings/inheritedAccess'
	import { useFolderDefaultPermissionedAs } from '$lib/components/useFolderDefaultPermissionedAs.svelte'
	import {
		FlowService,
		type Flow,
		type PathScript,
		type InputTransform,
		type TriggersCount,
		CaptureService
	} from '$lib/gen'
	import { initHistory, redo, undo } from '$lib/history.svelte'
	import { VERSION_PAGE_SIZE } from '$lib/components/diff_drawer'
	import { cleanFlowForComparison } from './flows/flowDeploymentDiff'
	import {
		clearLinkedAgentTools,
		linkedAgentToolsForScope,
		linkedToolsScope,
		linkedAgentToolsVersion,
		migrateLinkedAgentToolsScope
	} from '$lib/components/flows/linkedAgentToolsStore.svelte'
	import { enterpriseLicense, userStore, userWorkspaces, usedTriggerKinds } from '$lib/stores'
	import {
		generateRandomString,
		orderedJsonStringify,
		readFieldsRecursively,
		isMac,
		userPathPrefix,
		type Item,
		type Value,
		emptyString
	} from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { Drawer } from '$lib/components/common'
	import DeployOverrideConfirmationModal from '$lib/components/common/confirmationModal/DeployOverrideConfirmationModal.svelte'
	import FlowChangesReview from './flows/header/FlowChangesReview.svelte'
	import { flushAllPendingEditorChanges } from './pendingEditorFlush'

	import { getContext, onDestroy, setContext, tick, untrack, type Snippet } from 'svelte'
	import PageHeaderContent from '$lib/components/PageHeaderContent.svelte'
	import PathEditPopover from '$lib/components/PathEditPopover.svelte'
	import { pageHeader } from '$lib/components/pageHeaderRegistry.svelte'
	import { writable } from 'svelte/store'
	import CenteredPage from './CenteredPage.svelte'
	import { Badge, Button } from './common'
	import FlowEditor from './flows/FlowEditor.svelte'
	import ScriptEditorDrawer from './flows/content/ScriptEditorDrawer.svelte'
	import WorkspaceScriptSettingsDrawer from './flows/content/WorkspaceScriptSettingsDrawer.svelte'
	import FlowEditorDrawer from './flows/content/FlowEditorDrawer.svelte'
	import { dfs as dfsApply } from './flows/dfs'
	import { dropStaleStepLocks } from './flows/staleStepLocks'
	import {
		claimLinkedToolsFetch,
		invalidateLinkedToolsFetches,
		publishLinkedAgentTools
	} from './flows/flowState'
	import FlowImportExportMenu from './flows/header/FlowImportExportMenu.svelte'
	import {
		FLOW_TEST_SESSION_KEY,
		FlowTestSession,
		setFlowTestSession,
		withSchemaDefaults
	} from './flows/testing/flowTestSession.svelte'
	import FlowTestSessionHost from './flows/testing/FlowTestSessionHost.svelte'
	import TestFlowButton, {
		KEY_TESTS_FLOW_ON,
		pressTestFlow
	} from './flows/testing/TestFlowButton.svelte'
	import type {
		ExtendedOpenFlow,
		FlowEditorContext,
		FlowInput,
		FlowInputEditorState
	} from './flows/types'
	import { setFlowPanelPlacementTelemetry } from './flows/flowEditorTelemetry'
	import {
		FLOW_OVERVIEW_ID,
		FLOW_POPUP_SELECTOR,
		SelectionManager
	} from './graph/selectionUtils.svelte'
	import { NoteEditor } from './graph/noteEditor.svelte'
	import { setNoteEditorContext } from './graph/noteEditor.svelte'
	import { GroupEditor, setGroupEditorContext } from './graph/groupEditor.svelte'
	import { cleanFlow } from './flows/utils.svelte'
	import {
		DiffIcon,
		EllipsisVertical,
		HistoryIcon,
		FileJson,
		Settings,
		CircleAlert,
		DollarSign,
		StickyNote,
		Undo,
		Redo,
		UserPlus,
		Disc
	} from 'lucide-svelte'
	import { downloadRecordingJson } from './recording/runRecording'
	import { flowRunRecording } from './flows/testing/flowRunRecording'
	import { muteErrorHandlerMenuItem } from './details/errorHandlerToggle'
	import { useDeployedItem } from './details/deployedItem.svelte'
	import ShareDialog from './itemSettings/ShareDialog.svelte'
	import FirstDeployDialog, {
		applyFirstDeployMembers,
		type FirstDeployChoice
	} from './itemSettings/FirstDeployDialog.svelte'
	import ShareButton from './itemSettings/ShareButton.svelte'
	import Awareness from './Awareness.svelte'
	import { getAllModules } from './flows/flowExplorer'
	import { type FlowCopilotContext } from './copilot/flow'
	import { collectFlowNodes } from './flows/flowTree'
	import { loadFlowModuleState } from './flows/flowStateUtils.svelte'
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import FlowHistory from './flows/FlowHistory.svelte'
	import EditorHeader from './EditorHeader.svelte'
	import AutosaveIndicator from './AutosaveIndicator.svelte'
	import type { FlowBuilderWhitelabelCustomUi } from './custom_ui'
	import FlowYamlEditor from './flows/header/FlowYamlEditor.svelte'
	import { type TriggerContext, type ScheduleTrigger } from './triggers'
	import type { SavedAndModifiedValue } from './common/confirmationModal/unsavedTypes'
	import DeployButton, { type DeployDropdownItem } from './DeployButton.svelte'
	import { flowUsesWorkspaceScripts, warnAfterDedicatedDeploy } from '$lib/workspaceImports'
	import OpenInSessionButton from './sessions/OpenInSessionButton.svelte'
	import { invalidateWorkspacePaths } from './PathNameAutocomplete.svelte'
	import {
		deployTriggers,
		runnableTriggerDrafts,
		updateTriggersCount,
		type Trigger
	} from './triggers/utils'
	import DraftChangesConfirmationModal from './common/confirmationModal/DraftChangesConfirmationModal.svelte'
	import {
		agentDraftCanWrite,
		linkedAgentPaths,
		loadLinkedAgentDrafts,
		type LinkedAgentDraft
	} from './flows/linkedAgentDrafts'
	import { agentDraftDeployRefusal } from './flows/agentDraft.svelte'
	import { markAgentWritten } from './flows/agentEditorStore.svelte'
	import { logReusableAgentUsage } from './flows/agentTelemetry'
	import { deployDraft, keepFailedTriggerDraft } from '$lib/utils_draft_deploy'
	import { getUserExt } from '$lib/user'
	import { Triggers } from './triggers/triggers.svelte'
	import { StepsInputArgs } from './flows/stepsInputArgs.svelte'
	import { aiChatManager } from './copilot/chat/AIChatManager.svelte'
	import { validateRetryConfig } from '$lib/utils'
	import {
		setStepHistoryLoaderContext,
		StepHistoryLoader,
		type stepState
	} from './stepHistoryLoader.svelte'
	import type { FlowBuilderProps } from './flow_builder'
	import { ModulesTestStates } from './modulesTest.svelte'
	import FlowAssetsHandler, { initFlowGraphAssetsCtx } from './flows/FlowAssetsHandler.svelte'
	import { editInForkAllowed, editInForkLabel, openEditInFork } from '$lib/utils/editInFork'
	import { isCloudHosted } from '$lib/cloud'
	import { UserDraft } from '$lib/userDraft.svelte'
	import { assertDraftSaved } from './sessions/pageDrawerSession'
	import { setOpenInSessionHandoff } from './sessions/openInSessionContext'
	import { setEditorStoragePath } from './editorStoragePathContext'
	import { isMintedDraftPath } from '$lib/itemPath'
	import { isTriggerStep } from './flows/flowStepSettings'
	import {
		useEditRights,
		useRoleCapabilities,
		useScheduleLock,
		useTriggerLock
	} from '$lib/operatorWriteRights'
	import { capabilitiesIn } from '$lib/roleCapabilities'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'
	const triggerLock = useTriggerLock()
	const scheduleLock = useScheduleLock()
	const roleCaps = useRoleCapabilities()
	const editRights = useEditRights()

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)

	let {
		initialPath = $bindable(''),
		/** The draft row's own path (the URL path). Unlike `initialPath`, which the
		 *  route re-seeds from a draft-only flow's `draft_path` so the topbar shows
		 *  the pending name, this stays where the item actually is. */
		userDraftPath = '',
		onTakeLatest = undefined,
		pathStoreInit = undefined,
		newFlow,
		selectedId,
		initialArgs = {},
		loading = false,
		flowStore,
		flowStateStore,
		savedFlow = $bindable(undefined),
		diffDrawer = undefined,
		customUi = {},
		disableAi = false,
		disabledFlowInputs = false,
		savedPrimarySchedule = undefined,
		version = undefined,
		draftBaseVersion = undefined,
		draftTriggersFromUrl = undefined,
		selectedTriggerIndexFromUrl = undefined,
		children,
		loadedFromHistoryFromUrl,
		noInitial = false,
		liveEditorDraftStoragePath = undefined,
		autosaveWorkspace = undefined,
		autosavePath = undefined,
		onDeploy,
		onDeployError,
		onDetails,
		detailsHref,
		onHistoryRestore,
		onNavigate,
		onResetToDeployed,
		loadedFromDraft = false,
		othersDraftsCount = 0,
		onOpenOthersDrafts,
		onTestJob,
		condensedHeader = false,
		/** True for the route's own editor: its top bar becomes the page header. */
		ownsPageHeader = false
	}: FlowBuilderProps = $props()

	// Top-bar button size + bar height. Condensed (session preview) uses the
	// smallest well-supported unified size (`sm`) so the bar is thinner.
	// In the page header the buttons ride a 40px band, the same size the condensed session-pane
	// header uses.
	const headerBtnSize = $derived(condensedHeader || ownsPageHeader ? 'sm' : 'md')

	// The workspace this editor operates on: deploy, save-draft, trigger loading
	// and the AutosaveIndicator all target it. Falls back to the global store, so
	// the full-page editor is unchanged; the sessions preview overrides it to the
	// session's (forked) workspace, so an embedded editor acts on the session's
	// fork rather than the navigation workspace (`workspaceStore`, which stays put).
	// indicatorPath is the matching draft path.
	const opWorkspace = $derived(autosaveWorkspace ?? $operatingWorkspace)
	const indicatorPath = $derived(autosavePath ?? liveEditorDraftStoragePath)

	let initialPathStore = writable(initialPath)

	let savedOnBehalfOfEmail = writable<string | undefined>(savedFlow?.on_behalf_of_email)
	let savedOnBehalfOfPermissionedAs = writable<string | undefined>(savedFlow?.on_behalf_of)
	let deployDialogOpen = $state(false)
	let deployDialogMsg = $state('')
	let deployButton: DeployButton | undefined = $state(undefined)

	// Keep savedOnBehalfOfEmail in sync as the flow loads. Once deployed, the deployed row says
	// who the flow runs as: `savedFlow` carries its draft's user. A flow that runs on behalf of
	// nobody has no email field at all, so its absence is synced too.
	$effect(() => {
		const saved = deployedRowPath ? deployedItem.current : savedFlow
		if (saved) {
			savedOnBehalfOfEmail.set(saved.on_behalf_of_email)
			savedOnBehalfOfPermissionedAs.set(saved.on_behalf_of)
		}
	})

	// used for new flows for captures
	let fakeInitialPath = userPathPrefix($userStore?.username) + generateRandomString(12)

	// Used by multiplayer deploy collision warning
	let deployedValue: Value | undefined = $state(undefined) // Value to diff against
	let deployedLabel: string | undefined = $state(undefined) // Names it in the diff
	/** The flow_version the payload in `deployedValue` came from, so the picker marks that
	 *  one as head rather than trusting the history's first row. */
	let deployedVersionShown: number | undefined = $state(undefined)
	let deployedBy: string | undefined = $state(undefined) // Author
	let confirmCallback: () => void = $state(() => {}) // What happens when user clicks `override` in warning
	let open: boolean = $state(false) // Is confirmation modal open

	// Draft changes (triggers + linked agents) confirmation modal
	let draftChangesModalOpen = $state(false)
	/** The unsaved agent drafts the pending deploy found. Loaded rather than derived: it takes a
	 *  request per linked agent, so it is resolved when the deploy asks. */
	let draftAgents = $state<LinkedAgentDraft[]>([])
	let agentCanWrite = $state<Record<string, boolean>>({})
	let agentRefusal = $state<Record<string, string | undefined>>({})

	/** What the dialog's confirm hands back to `saveFlow`. */
	type DraftChangesToDeploy = { triggers: Trigger[]; agents: LinkedAgentDraft[] }

	// Top-bar responsive collapse. Measured via bind:clientWidth — we can't
	// rely on viewport `md:` because the editor lives inside other panes
	// (session pane, drawer, etc.) where the viewport stays wide.
	/** Held by the rename popover while it is open; the band's trail reads it so the path does not
	 *  reflow under the pointer as the user types. */
	let pathSnapshot = $state<string | undefined>(undefined)

	let topbarWidth = $state(0)
	const barWidth = $derived(ownsPageHeader ? pageHeader.barWidth : topbarWidth)
	// In the page header the bar folds the buttons (`actionFolds` below), once its breadcrumb has
	// given all it can; anywhere else this editor's own top bar is theirs alone.
	const compactTopbar = $derived(
		ownsPageHeader ? pageHeader.actionFold >= 1 : topbarWidth > 0 && topbarWidth < 720
	)
	const phoneTopbar = $derived(ownsPageHeader && pageHeader.actionFold >= 2)
	const tightTopbar = $derived(ownsPageHeader && pageHeader.actionFold >= 3)

	const diffEnabled = $derived(customUi?.topBar?.diff != false)
	let flowEditor = $state<FlowEditor>()
	const review = $derived.by(() => flowEditor?.getDiffManager())
	const showingReview = $derived(
		review?.hasPendingChanges || (review?.canUndoReview && !aiChatManager.autoAcceptEditsActive)
	)
	// Nothing to compare against until a deployed version exists.
	const diffDisabled = $derived(!savedFlow || newFlow || savedFlow?.no_deployed === true)
	const diffTitle = $derived(
		diffDisabled ? 'Deploy this flow once to compare against the deployed version' : 'Diff'
	)
	// The narrow bar (sessions) and the width-collapsed one have no room for a Diff
	// button, so it moves into the menu ahead of Deployment History instead of
	// dropping out of reach.
	const diffInMenu = $derived(
		condensedHeader || compactTopbar || phoneTopbar || diffDisabled || showingReview
	)
	const diffMenuItems: Item[] = $derived(
		diffEnabled && diffInMenu
			? [
					{
						displayName: 'Diff',
						icon: DiffIcon,
						action: () => openDiffDrawer(),
						disabled: diffDisabled,
						tooltip: diffDisabled ? diffTitle : undefined
					}
				]
			: []
	)
	let confirmDeploymentCallback: (toDeploy: DraftChangesToDeploy) => void = () => {}

	let reviewMenu = $state<FlowChangesReview>()

	async function handleDraftChangesConfirmed(
		event: CustomEvent<{ selectedTriggers: Trigger[]; selectedAgents: LinkedAgentDraft[] }>
	) {
		const { selectedTriggers, selectedAgents } = event.detail
		// Continue with saving the flow
		draftChangesModalOpen = false
		confirmDeploymentCallback({ triggers: selectedTriggers, agents: selectedAgents })
	}

	/** Deploy each selected agent's draft, the same way the Review & Deploy page deploys the same
	 *  row: hand the path to `deployDraft` and let it promote whatever the draft holds, with no
	 *  re-read to check it still matches what the dialog listed. Agents left out keep their draft
	 *  untouched. */
	async function deployAgentDrafts(agents: LinkedAgentDraft[]) {
		const ws = opWorkspace
		if (!ws) return
		for (const listed of draftAgents) {
			// Only the rows the dialog gave a choice on. A `Read-only` or `Invalid config` agent can
			// never be selected, so counting it as "kept" would record a decision the user was never
			// offered and bias the pair towards keeping.
			const selectable = agentCanWrite[listed.path] !== false && !agentRefusal[listed.path]
			if (selectable && !agents.some((a) => a.path === listed.path)) {
				logReusableAgentUsage('draft_kept_on_deploy')
			}
		}
		for (const agent of agents) {
			// Writes the resource, deletes the draft row, and clears the local hint and the workspace
			// drafts cache. A failure aborts the flow save the way a failing trigger does, rather than
			// deploying a flow against agents that were meant to change with it.
			const deployed = await deployDraft('resource', agent.path, ws, {
				draftOnly: agent.noDeployed
			})
			if (!deployed.success) {
				throw new Error(`Could not deploy agent ${agent.path}: ${deployed.error}`)
			}
			// Nothing was promoted: the draft had gone by the time the helper read it. Saying the agent
			// deployed would be a lie about the one thing the toggle decides.
			if (deployed.noop) {
				throw new Error(
					`The draft for ${agent.path} was deployed or discarded elsewhere while this deploy ran, so nothing was written for it.`
				)
			}
			// `deployDraft` deletes the server row but leaves any in-memory cell for this key, and that
			// cell is what `agentDraftState` prefers — a still-mounted holder would otherwise keep
			// feeding a phantom draft to the cards and to the next deploy dialog. Local only: `remove`
			// would POST a second delete, debounced and past the baseline the first one cleared.
			UserDraft.forgetLocal('resource', agent.path, { workspace: ws })
			// Every linked card and the graph key on this to refetch the agent they display.
			markAgentWritten(ws, agent.path)
			logReusableAgentUsage('draft_deployed_with_flow')
		}
	}

	// Inside an AI session pane (SessionEditorTarget injects an aiChatManager via
	// context) the collaborator presence badge is spurious: the editor is embedded
	// in the shared /sessions URL under the session's own workspace identity, so
	// presence keyed on that URL leaks a phantom self-badge. Hide it here.
	const inSessionPane = !!getContext('aiChatManager')
	// Share and the first-deploy dialog belong to Windmill's own editors: an embedding host (the
	// SDK, the flow drawer) can lock the path, which the dialog would let the user change.
	const offersSharing = $derived(ownsPageHeader || inSessionPane)

	setFlowPanelPlacementTelemetry(!inSessionPane)

	async function needsReview() {
		flushAllPendingEditorChanges()
		await tick()
		if (!review?.hasPendingChanges) return !session.checkPendingEdits()
		reviewMenu?.requestReview()
		return true
	}

	export function getInitialAndModifiedValues(): SavedAndModifiedValue {
		return {
			savedValue: savedFlow,
			modifiedValue: {
				...flowStore.val,
				// `$pathStore` is the live-edited path (the rename popover binds it).
				// `flowStore.val.path` doesn't track those edits, so without this the
				// rename wouldn't show up in the diff and the unsaved-changes warning
				// wouldn't fire when leaving with a pending rename.
				path: $pathStore,
				draft_triggers: structuredClone(triggersState.getDraftTriggersSnapshot())
			}
		}
	}
	let onLatest = true
	async function compareVersions() {
		// Compare the draft's pinned fork base against the current head when editing
		// a draft, else the load-time head. This catches both a concurrent deploy
		// (head moved since open) AND a stale draft reopened after a deploy (head ==
		// load-time head, but the draft was forked from an older version).
		const base = draftBaseVersion ?? (version != null ? String(version) : undefined)
		if (base === undefined) {
			return
		}
		try {
			if (initialPath && initialPath != '') {
				const flowVersion = await FlowService.getFlowLatestVersion({
					workspace: opWorkspace!,
					path: initialPath
				})

				onLatest = flowVersion != null && base === String(flowVersion.id)
			} else {
				onLatest = true
			}
		} catch (err) {
			console.error('Error comparing versions', err)
			onLatest = true
		}
	}

	const primaryScheduleStore = writable<ScheduleTrigger | undefined | false>(
		untrack(() => savedPrimarySchedule)
	) // kept for legacy reasons
	const triggersCount = writable<TriggersCount | undefined>(undefined)
	const simplifiedPoll = writable(false)

	// used to set the primary schedule in the legacy primaryScheduleStore
	export function setPrimarySchedule(schedule: ScheduleTrigger | undefined | false) {
		primaryScheduleStore.set(schedule)
	}

	export function setDraftTriggers(triggers: Trigger[] | undefined) {
		triggersState.selectedTriggerIndex = undefined
		triggersState.setTriggers([
			...triggersState.triggers.filter((t) => !t.isDraft && !t.draftConfig),
			...runnableTriggerDrafts(triggers)
		])
		void loadTriggers()
	}

	export function setSelectedTriggerIndex(index: number | undefined) {
		triggersState.selectedTriggerIndex = index
	}

	let loadingSave = $state(false)

	// Ctrl/Cmd+S forces an immediate save of whatever the page-level
	// autosave has pending. Unlike ScriptBuilder we don't have a direct
	// Monaco ref to flush — any focused module Monaco's pending text is
	// constrained by the editor's own ~1s max-wait cap, so the flush
	// here picks up whatever's already in `pendingSaveOpts`. Worst case
	// the user's very last keystroke (<1s ago) isn't in this POST and
	// follows in the next autosave round.
	//
	// No toast — the AutosaveIndicator narrates the flush (Saving... →
	// Saved / Save failed). A toast here would also lie on network
	// failure: `flush` never rejects (postSave catches and routes errors
	// to the failures map), so the success branch fired regardless.
	export async function saveDraft(): Promise<void> {
		if (!opWorkspace || !liveEditorDraftStoragePath) return
		await UserDraftDbSyncer.flush({
			workspace: opWorkspace,
			itemKind: 'flow',
			path: liveEditorDraftStoragePath
		})
	}

	// Monaco swallows the keydown, so an editor with focus never reaches the
	// window handler; Editor/SimpleEditor/TemplateEditor re-broadcast it
	// (untyped event, hence the manual listener). A step's code editor also
	// flushes through its `formatAction`, and a redundant flush is a no-op.
	const hostActive = overlayHostActive()
	$effect(() => {
		const onSaveShortcut = () => hostActive() && saveDraft()
		window.addEventListener('wm-monaco-save-shortcut', onSaveShortcut)
		return () => window.removeEventListener('wm-monaco-save-shortcut', onSaveShortcut)
	})

	// Materialize a brand-new flow's draft before the session preview loads it by
	// path — an untouched new flow never autosaved, so forcePersist is the only
	// thing that creates the row. Gated to never-deployed: forcePersist skips the
	// discardIf baseline, safe only when there is none.
	async function persistDraftForSession(): Promise<void> {
		await saveDraft()
		if (!opWorkspace || !liveEditorDraftStoragePath) return
		if (newFlow) {
			await UserDraft.forcePersist('flow', liveEditorDraftStoragePath, { workspace: opWorkspace })
		}
		assertDraftSaved({
			workspace: opWorkspace,
			itemKind: 'flow',
			path: liveEditorDraftStoragePath
		})
	}

	export function computeUnlockedSteps(flow: Flow) {
		return Object.fromEntries(
			getAllModules(flow.value.modules, flow.value.failure_module)
				.filter((m) => m.value.type == 'script' && m.value.hash == null)
				.map((m) => [m.id, (m.value as PathScript).path])
		)
	}

	async function handleSaveFlow(deploymentMsg?: string) {
		pendingFirstDeploy = undefined
		if (await needsReview()) return
		if (neverDeployed && firstDeployDialog) {
			// The dialog also asks who the flow runs on behalf of, for the path it chose.
			const reviewTriggers = () => triggersState.runnableDrafts.length > 0
			const needsTriggerReview = reviewTriggers()
			const choice = await firstDeployDialog.ask({
				kind: 'flow',
				reviewTriggers: needsTriggerReview,
				summary: flowStore.val.summary ?? '',
				path: $pathStore,
				runAs: {
					email: flowStore.val.on_behalf_of_email,
					permissionedAs: flowStore.val.on_behalf_of,
					targetWorkspace: opWorkspace ?? ''
				}
			})
			if (!choice) return
			if (needsTriggerReview && !reviewTriggers()) {
				sendUserToast('The triggers changed. Review the flow before deploying.', true)
				return
			}
			flowStore.val.summary = choice.summary
			$pathStore = choice.path
			if (choice.runAs) {
				flowStore.val.on_behalf_of_email = choice.runAs.email
				flowStore.val.on_behalf_of = choice.runAs.permissionedAs
			}
			pendingFirstDeploy = choice
			await deployFlow(choice.message)
			return
		}
		// Compares against the user deployed right now, which updates the saved stores; a failed
		// lookup asks rather than trusting the draft's user.
		const deployed = deployedRowPath ? await deployedItem.refetch() : undefined
		const asksRunAs =
			(!!deployedRowPath && !deployed) ||
			// Asks while the folder default is loading: the backend would apply it unconfirmed.
			folderDefault.loading ||
			deployAsksOnBehalfOf('flow', {
				user: actingUser,
				email: flowStore.val.on_behalf_of_email,
				permissionedAs: flowStore.val.on_behalf_of,
				savedEmail: deployed?.on_behalf_of_email,
				savedPermissionedAs: deployed?.on_behalf_of,
				folderDefault: folderDefault.value
			})
		const from = deployedRowPath
		if (
			shareDialog &&
			from &&
			movesToAnotherOwner(from, $pathStore) &&
			!(await shareDialog.confirmMove('flow', from, $pathStore, asksRunAs ? 'Next' : 'Deploy'))
		) {
			return
		}
		if (asksRunAs) {
			deployDialogMsg = deploymentMsg ?? ''
			deployDialogOpen = true
			return
		}
		await deployFlow(deploymentMsg)
	}

	let shareDialog: ShareDialog | undefined = $state()
	let firstDeployDialog: FirstDeployDialog | undefined = $state()
	/** Where a deploy from this editor left the flow, which an embedder may keep mounted: the
	 *  route's path then still names the draft or the pre-rename row. */
	let deployedPath: string | undefined = $state()
	const neverDeployed = $derived(
		deployedPath === undefined && (newFlow || initialPath == '' || savedFlow?.no_deployed === true)
	)
	let pendingFirstDeploy: FirstDeployChoice | undefined = undefined
	// Where the deployed flow is, which a staged path change moves it from: `initialPath` is
	// re-seeded from a staged rename.
	const deployedRowPath = $derived(
		neverDeployed ? undefined : (deployedPath ?? (userDraftPath || initialPath))
	)

	function openShare() {
		if (!deployedRowPath) return
		shareDialog?.openDialog('flow', deployedRowPath, {
			source: 'editor_header',
			fromEditor: true,
			stagedPath: $pathStore
		})
	}

	async function deployFlow(deploymentMsg?: string) {
		await compareVersions()
		if (onLatest || initialPath == '' || newFlow) {
			// Handle directly
			await saveFlow(deploymentMsg)
		} else {
			// We need it for diff
			await syncWithDeployed()

			if (
				deployedValue &&
				flowStore.val &&
				orderedJsonStringify(cleanFlowForComparison(deployedValue)) ===
					orderedJsonStringify(cleanFlowForComparison({ ...flowStore.val, path: $pathStore }))
			) {
				await saveFlow(deploymentMsg)
			} else {
				// Handle through confirmation modal
				confirmCallback = async () => {
					await saveFlow(deploymentMsg)
				}
				// Open confirmation modal
				open = true
			}
		}
	}
	async function syncWithDeployed(opening?: number) {
		const flow = await FlowService.getFlowByPath({
			workspace: opWorkspace!,
			// The draft row's own path, not `initialPath` — the route re-seeds that from
			// the draft's `draft_path` so the topbar shows the pending name, which after
			// someone renames the item still names the old location. Comparing against
			// that fetches the row left behind there instead of the live one.
			path: userDraftPath || initialPath
		})
		// A superseded opening must not write these: the current one would then render
		// and offer Take latest against the older head.
		if (opening != null && !diffDrawer?.ownsOpening(opening)) return
		deployedValue = flow
		deployedBy = flow.edited_by
		deployedVersionShown = flow.version_id
		// Names the deployed side of the diff. Without it the reader is shown two panes
		// and told nothing about what the left one is.
		deployedLabel = `Deployed${flow.version_id != null ? ` ${flow.version_id}` : ''}${flow.edited_by ? ` by ${flow.edited_by}` : ''} · latest`
	}

	async function saveFlow(deploymentMsg?: string, toDeploy?: DraftChangesToDeploy): Promise<void> {
		if (!toDeploy) {
			// Draft triggers and drafts on the agents this flow links: both are unsaved changes the
			// deploy would otherwise leave behind, so they are confirmed together.
			const draftTriggers = triggersState.runnableDrafts
			try {
				draftAgents = [
					...(
						await loadLinkedAgentDrafts(linkedAgentPaths(flowStore.val.value), opWorkspace)
					).values()
				]
			} catch (err: any) {
				// If linked drafts could not be read, their absence in the dialog would be misleading.
				onDeployError?.({ error: err })
				sendUserToast(`The flow could not be saved: ${err?.body ?? err}`, true)
				return
			}
			agentCanWrite = {}
			agentRefusal = {}
			if (draftAgents.length > 0) {
				// One lookup for the whole list: an agent lives in a folder, and the groups and admin
				// flag that answer for it are per workspace, so the nav user would answer for the wrong
				// membership when a session editor operates on another workspace.
				const user = (await getUserExt(opWorkspace ?? '')) ?? operatingUser.in(opWorkspace)
				const caps = capabilitiesIn(
					user,
					$userWorkspaces.find((w) => w.id === opWorkspace)
				)
				agentCanWrite = Object.fromEntries(
					draftAgents.map((a) => [a.path, agentDraftCanWrite(a, user, caps)])
				)
				// The path is passed, so a draft that renames the agent is refused here too: a rename is
				// the agent editor's to deploy, and this dialog lists the agent under the path the flow
				// links.
				agentRefusal = Object.fromEntries(
					draftAgents.map((a) => [a.path, agentDraftDeployRefusal(a.state, a.path)])
				)
			}
			if (draftTriggers.length > 0 || draftAgents.length > 0) {
				draftChangesModalOpen = true
				confirmDeploymentCallback = async (confirmed: DraftChangesToDeploy) => {
					await saveFlow(deploymentMsg, confirmed)
				}
				return
			}
		}
		// AI edits can arrive while a deploy dialog or the version check is open.
		if (await needsReview()) return
		const triggersToDeploy = toDeploy?.triggers ?? []

		loadingSave = true
		try {
			const flow = cleanFlow(flowStore.val)

			if (flow.value?.modules) {
				const validationErrors: string[] = []
				dfsApply(flow.value.modules, (module) => {
					const error = validateRetryConfig(module.retry)
					if (error) {
						validationErrors.push(`Step '${module.id}': ${error}`)
					}
				})

				if (flow.value.failure_module) {
					// add validation logic here for failure module
				}

				if (flow.value.preprocessor_module) {
					// add validation logic here for preprocessor module
				}

				if (validationErrors.length > 0) {
					throw new Error(validationErrors.join('\n'))
				}
			}
			// console.log('flow', computeUnlockedSteps(flow)) // del
			// loadingSave = false // del
			// return

			// The flow should land on top of the agent set it was tested against.
			await deployAgentDrafts(toDeploy?.agents ?? [])

			// `newFlow` comes from the embedder, and updating a path that has no
			// deployed flow 404s. Confirm with the server before taking the update
			// branch so a first deploy still lands.
			let isNewFlow = newFlow && !deployedPath
			if (!isNewFlow) {
				try {
					isNewFlow =
						initialPath === '' ||
						!(await FlowService.existsFlowByPath({ workspace: opWorkspace!, path: initialPath }))
				} catch (err) {
					// Unreachable check: keep the caller's intent rather than failing the deploy.
					console.error('Could not check flow existence', err)
				}
			}

			// The editor clears a step's lock when its code is edited, but a draft written elsewhere
			// can hold a step whose code changed and whose lock did not. A failed lookup skips the
			// check rather than blocking the deploy.
			const liveFlow = isNewFlow
				? undefined
				: await FlowService.getFlowByPath({
						workspace: opWorkspace!,
						path: userDraftPath || initialPath
					}).catch(() => undefined)
			dropStaleStepLocks(flow.value, liveFlow?.value)

			if (isNewFlow) {
				await FlowService.createFlow({
					workspace: opWorkspace!,
					requestBody: {
						path: $pathStore,
						skip_draft_deletion: triggersToDeploy.length > 0 || undefined,
						summary: flow.summary ?? '',
						description: flow.description ?? '',
						value: flow.value,
						schema: flow.schema,
						ws_error_handler_muted: flow.ws_error_handler_muted,
						tag: flow.tag,
						dedicated_worker: flow.dedicated_worker,
						visible_to_runner_only: flow.visible_to_runner_only,
						on_behalf_of_email: flow.on_behalf_of_email,
						on_behalf_of: flow.on_behalf_of,
						preserve_on_behalf_of: flow.on_behalf_of_email ? true : undefined,
						deployment_message: deploymentMsg || undefined,
						labels: (flow as any).labels,
						// Sent explicitly: an omitted field keeps the deployed value.
						job_token_scopes: flow.job_token_scopes ?? null
					}
				})
				// Gated for operators without `manage_triggers`, who cannot have captures to move.
				if (!$triggerLock) {
					await CaptureService.moveCapturesAndConfigs({
						workspace: opWorkspace!,
						path: fakeInitialPath,
						requestBody: {
							new_path: $pathStore
						},
						runnableKind: 'flow'
					})
				}
			} else {
				await FlowService.updateFlow({
					workspace: opWorkspace!,
					path: initialPath,
					requestBody: {
						path: $pathStore,
						skip_draft_deletion: triggersToDeploy.length > 0 || undefined,
						summary: flow.summary,
						description: flow.description ?? '',
						value: flow.value,
						schema: flow.schema,
						tag: flow.tag,
						dedicated_worker: flow.dedicated_worker,
						// Muting applies to the deployed flow at once, from the editor menu or the flow's
						// page, and the backend unmutes on an omitted value: keep the one deployed now.
						ws_error_handler_muted: liveFlow
							? liveFlow.ws_error_handler_muted
							: flow.ws_error_handler_muted,
						visible_to_runner_only: flow.visible_to_runner_only,
						on_behalf_of_email: flow.on_behalf_of_email,
						on_behalf_of: flow.on_behalf_of,
						preserve_on_behalf_of: flow.on_behalf_of_email ? true : undefined,
						deployment_message: deploymentMsg || undefined,
						labels: (flow as any).labels,
						// Sent explicitly: an omitted field keeps the deployed value.
						job_token_scopes: flow.job_token_scopes ?? null
					}
				})
			}

			// New/updated path now exists server-side — drop the autocomplete
			// cache so it shows up immediately instead of after the 60s TTL.
			invalidateWorkspacePaths(opWorkspace!)

			const failed = await deployTriggers(
				triggersToDeploy,
				opWorkspace,
				!!actingUser?.is_admin || !!actingUser?.is_super_admin,
				usedTriggerKinds,
				$pathStore
			)
			const { draft_triggers: _, ...newSavedFlow } = flowStore.val
			savedFlow = {
				...structuredClone($state.snapshot(newSavedFlow)),
				path: $pathStore
			} as Flow
			if (failed.length) flowStore.val.draft_triggers = failed
			else delete flowStore.val.draft_triggers
			session.history.moveTo($pathStore)
			deployedPath = $pathStore
			setDraftTriggers(failed)
			if (pendingFirstDeploy) {
				const { members } = pendingFirstDeploy
				pendingFirstDeploy = undefined
				await applyFirstDeployMembers(opWorkspace!, 'flow', $pathStore, members)
			}
			if (failed.length) {
				await tick()
				const result = await keepFailedTriggerDraft({
					workspace: opWorkspace!,
					itemKind: 'flow',
					path: $pathStore,
					storagePath: indicatorPath || $pathStore,
					firstDeploy: isNewFlow,
					draft: $state.snapshot(newSavedFlow),
					failed: $state.snapshot(failed)
				})
				loadingSave = false
				sendUserToast(result.error, true)
				onDeployError?.({ error: new Error(result.error) })
				if (result.saved && indicatorPath && indicatorPath !== $pathStore) {
					onNavigate?.({
						kind: 'flow',
						path: $pathStore,
						summary: flow.summary ?? '',
						hasDraft: true
					})
				}
				return
			}
			loadingSave = false
			// Settings shows the deployed run-as user while the editor stays open, a session's
			// included: read the version just written.
			void deployedItem.refetch()
			deployButton?.clearMessage()
			if (flow.dedicated_worker) {
				warnAfterDedicatedDeploy('flow', $pathStore, flowUsesWorkspaceScripts(flow.value))
			}
			onDeploy?.({ path: $pathStore })
		} catch (err) {
			onDeployError?.({ error: err })
			// this is so we can use the flow builder outside of sveltekit
			sendUserToast(`The flow could not be saved: ${err.body ?? err}`, true)
			loadingSave = false
		}
	}

	const selectionManager = new SelectionManager()
	const selectedIdStore = $derived(selectionManager.getSelectedId())

	// Hosts use 'settings-metadata' as their default when no specific step was requested.
	function openingSelection(requested: string | undefined): string {
		if (requested && requested !== 'settings-metadata') return requested
		return FLOW_OVERVIEW_ID
	}
	selectionManager.selectId(untrack(() => openingSelection(selectedId)))

	export function getSelectedId() {
		return selectedIdStore
	}

	const previewArgsStore = $state({
		val: untrack(() => withSchemaDefaults(initialArgs, flowStore.val.schema))
	})
	const scriptEditorDrawer = writable<ScriptEditorDrawer | undefined>(undefined)
	const workspaceScriptSettingsDrawer = writable<WorkspaceScriptSettingsDrawer | undefined>(
		undefined
	)
	const flowEditorDrawer = writable<FlowEditorDrawer | undefined>(undefined)
	const history = initHistory(untrack(() => flowStore).val)
	const pathStore = writable<string>(untrack(() => pathStoreInit) ?? initialPath)
	const unnamedDraft = $derived(
		neverDeployed &&
			(!(pathSnapshot ?? $pathStore) || isMintedDraftPath(pathSnapshot ?? $pathStore))
	)
	// Only the flow's first deploy takes the folder's default user.
	const folderDefault = useFolderDefaultPermissionedAs(
		() => (neverDeployed ? $pathStore : undefined),
		() => opWorkspace
	)

	// Linked-agent tool resolutions are scoped by workspace + flow path, but publishers key by the
	// flow doc's own path while readers use the live-edited $pathStore — which diverge for renames
	// and renamed drafts. Sweep the doc-path bucket into the live scope on every rename and every
	// publish (initFlowState re-runs on session-draft sync and republishes under the doc path).
	let prevLinkedToolsScope = untrack(() => linkedToolsScope(opWorkspace, $pathStore))
	$effect(() => {
		linkedAgentToolsVersion()
		const scope = linkedToolsScope(opWorkspace, $pathStore)
		const docScope = linkedToolsScope(
			opWorkspace,
			(flowStore.val as { path?: string }).path ?? $pathStore
		)
		untrack(() => {
			if (scope !== prevLinkedToolsScope) {
				sweepLinkedToolsScope(prevLinkedToolsScope, scope, opWorkspace, true)
				prevLinkedToolsScope = scope
			}
			if (docScope !== scope) {
				sweepLinkedToolsScope(docScope, scope, opWorkspace, false)
			}
		})
	})

	// `renamed` distinguishes the two sources. After a rename every fetch still running against the
	// old scope is stale by definition, empty bucket or not — its result would land in a scope
	// readers have left and be swept forward later. The doc-scope sweep has no such cut-off: fetches
	// there belong to the refresh in progress, so it only acts once that scope holds something.
	function sweepLinkedToolsScope(
		from: string,
		to: string,
		ws: string | undefined,
		renamed: boolean
	) {
		const sourceHasTools = Object.keys(linkedAgentToolsForScope(from)).length > 0
		if (!renamed && !sourceHasTools) {
			return
		}
		invalidateLinkedToolsFetches(from)
		if (sourceHasTools) {
			migrateLinkedAgentToolsScope(from, to)
		}
		// Restart what that cancelled: a link still loading has nothing in `to`, whereas one whose
		// tools migrated is already current. A link changed in the same tick keeps the old agent's
		// tools here, so it is left for the watcher below, which compares links rather than presence.
		const resolved = linkedAgentToolsForScope(to)
		for (const [moduleId, agentPath] of linkedAgentEntries(linkedAgentRefs)) {
			if (resolved[moduleId] === undefined) {
				publishLinkedAgentTools(agentPath, ws, to, moduleId, true)
			}
		}
	}

	// Re-resolve linked agents whenever the set of links changes. Wholesale replacements — undo/redo,
	// YAML or AI apply, session restore — swap `agent` without re-running initFlowState, and the step
	// editor only watches the step it is mounted on, so an unselected step would keep showing (and
	// binding against) the previous agent's tools.
	let linkedAgentRefs = $derived(
		dfsApply(flowStore.val.value?.modules ?? [], (m) => m, { skipToolNodes: true })
			.flatMap((m) => {
				const value = m?.value as
					| { type?: string; agent?: string; tools?: { id: string; value?: unknown }[] }
					| undefined
				if (value?.type !== 'aiagent') {
					return []
				}
				const refs = value.agent ? [`${m.id}\u0000${value.agent}`] : []
				// A linked agent nested as a tool is invisible to the walk above (tool nodes are skipped
				// so resource-owned ids can't alias flow modules), yet it has its own store entry under
				// the ancestry-qualified key the step editor writes.
				for (const tool of value.tools ?? []) {
					const nested = tool?.value as { type?: string; agent?: string } | undefined
					if (nested?.type === 'aiagent' && nested.agent) {
						refs.push(`${m.id}/${tool.id}\u0000${nested.agent}`)
					}
				}
				return refs
			})
			.filter((x): x is string => x !== undefined)
			.join('\u0001')
	)
	// The link each module's stored tools belong to. Seeded with the top-level links only, because
	// those are exactly what initFlowState resolves — seeding the whole set would mark a nested
	// linked agent as current when nothing has fetched it, and seeding nothing would clear and
	// refetch every step on the first run.
	let publishedAgentByModule = untrack(() =>
		linkedAgentEntries(
			dfsApply(flowStore.val.value?.modules ?? [], (m) => m, { skipToolNodes: true })
				.map((m) => {
					const value = m?.value as { type?: string; agent?: string } | undefined
					return value?.type === 'aiagent' && value.agent
						? `${m.id}\u0000${value.agent}`
						: undefined
				})
				.filter((x): x is string => x !== undefined)
				.join('\u0001')
		)
	)
	$effect(() => {
		const refs = linkedAgentRefs
		const ws = opWorkspace
		const scope = linkedToolsScope(opWorkspace, $pathStore)
		untrack(() => {
			const next = linkedAgentEntries(refs)
			// Only links that actually changed are re-resolved, so a plain rename costs nothing: the
			// sweep above carries its buckets to the new scope and every entry compares equal. A
			// restore that renames and relinks in one tick still gets both.
			for (const [moduleId, agentPath] of next) {
				if (publishedAgentByModule.get(moduleId) === agentPath) {
					continue
				}
				// Drop the previous agent's tools up front: the fetch below lands later, and until it
				// does the graph and the step's binding editor would otherwise still be showing — and
				// writing overrides against — the tool ids of the agent that was just replaced.
				claimLinkedToolsFetch(scope, moduleId)
				clearLinkedAgentTools(scope, moduleId)
				publishLinkedAgentTools(agentPath, ws, scope, moduleId, true)
			}
			publishedAgentByModule = next
		})
	})

	function linkedAgentEntries(refs: string): Map<string, string> {
		const entries = new Map<string, string>()
		for (const entry of refs ? refs.split('\u0001') : []) {
			const [moduleId, agentPath] = entry.split('\u0000')
			entries.set(moduleId, agentPath)
		}
		return entries
	}

	// A nested editor's drawer has no autosave handle. Its own path identifies its runs,
	// even when the enclosing flow has a draft open in a session.
	setEditorStoragePath(
		() => deployedPath || indicatorPath || userDraftPath || initialPath || undefined
	)

	const aiBuilderShown = $derived(!disableAi && customUi?.topBar?.aiBuilder != false)
	const showFlowAiButton = $derived(aiBuilderShown && $roleCaps.flows !== 'compose')

	// Targets the draft path the editor loads/saves by, which for a new flow differs from
	// the live-edited friendly `$pathStore`. A drawer mount has none: its edits are in no
	// draft, so leaving for a session would lose them.
	const sessionOpen = $derived(
		indicatorPath
			? {
					target: { kind: 'flow' as const, path: indicatorPath },
					workspaceId: opWorkspace ?? undefined,
					beforeOpen: persistDraftForSession
				}
			: undefined
	)
	let openedEditor = $state(false)
	const start: NonNullable<FlowEditorContext['start']> = $state({
		prompt: '',
		welcome: () => welcome,
		manual: () => manualStart,
		canAddInput: () => !disabledFlowInputs,
		openEditor: () => (openedEditor = true),
		aiSource: () => ($roleCaps.run && showFlowAiButton && !inSessionPane ? sessionOpen : undefined)
	})
	const headerSessionOpen = $derived.by(() => {
		if (!aiBuilderShown || !sessionOpen) return
		if (
			start.aiSource() &&
			selectedIdStore === FLOW_OVERVIEW_ID &&
			!flowStore.val.value.modules?.length &&
			start.prompt.trim()
		) {
			return { ...sessionOpen, seedPrompt: start.prompt.trim() }
		}
		return sessionOpen
	})

	// Reaches the AI entry points inside a step (a failed test's "Fix in AI session", code
	// sent with ⌘K or Ctrl+L), which the recursive module wrapper sits too deep under to be
	// handed a prop. `selected` is the flow editor's own step param, so the session preview
	// opens on the step whose code the user was editing. Withheld under `disableAi` (same gate
	// as the graph toolbar's button): an embed that turned AI off must not get an
	// entry point that navigates the host out to /sessions.
	setOpenInSessionHandoff({
		source: (opts) =>
			disableAi || !sessionOpen
				? undefined
				: opts?.moduleId
					? { ...sessionOpen, previewParams: { selected: opts.moduleId } }
					: sessionOpen
	})

	$effect(() => {
		if (liveEditorDraftStoragePath === undefined || !opWorkspace) return
		const workspace = opWorkspace
		UserDraft.setLiveEditorDraft({
			workspace,
			itemKind: 'flow',
			storagePath: liveEditorDraftStoragePath,
			effectivePath: $pathStore
		})
		return () =>
			UserDraft.clearLiveEditorDraft('flow', {
				workspace,
				storagePath: liveEditorDraftStoragePath
			})
	})

	const showCaptureHint = writable<boolean | undefined>(undefined)
	const flowInputEditorStateStore = writable<FlowInputEditorState>()

	const stepsInputArgs = new StepsInputArgs()

	// Every caller is a deliberate "show me that panel" action (a toolbar button, the
	// preview's trigger shortcut), so the panel must open even in modal mode.
	function select(selectedId: string) {
		selectionManager.selectId(selectedId, { openPanel: true })
	}

	let insertButtonOpen = writable<boolean>(false)
	let modulesTestStates = new ModulesTestStates()
	let outputPickerOpenFns: Record<string, () => void> = $state({})
	const executionCount = writable(0)

	setContext<FlowEditorContext>('FlowEditorContext', {
		overview: {
			deployed: () => !neverDeployed,
			deployedFlow: () => deployedItem.current,
			version: () => version,
			draftBase: () => draftBaseVersion,
			compare: openDiffDrawer,
			canCompare: () => diffEnabled && !diffDisabled && !!diffDrawer
		},
		start,
		selectionManager,
		currentEditor: writable(undefined),
		previewArgs: previewArgsStore,
		scriptEditorDrawer,
		workspaceScriptSettingsDrawer,
		flowEditorDrawer,
		history,
		flowStateStore: untrack(() => flowStateStore),
		flowStore: untrack(() => flowStore),
		pathStore,
		stepsInputArgs,
		saveDraft,
		initialPathStore,
		fakeInitialPath,
		flowInputsStore: writable<FlowInput>({}),
		customUi: untrack(() => customUi),
		insertButtonOpen,
		executionCount,
		flowInputEditorState: flowInputEditorStateStore,
		modulesTestStates,
		outputPickerOpenFns,
		savedOnBehalfOfEmail,
		savedOnBehalfOfPermissionedAs,
		opWorkspace: () => opWorkspace,
		deployedPath: () => deployedRowPath
	})

	// Set up NoteEditor context for note editing capabilities
	const noteEditor = new NoteEditor(
		untrack(() => flowStore),
		() => {
			// Enable notes display when a note is created
			flowEditor?.enableNotes?.()
		}
	)
	setNoteEditorContext(noteEditor)

	// Set up GroupEditor context for group editing capabilities
	const groupEditor = new GroupEditor(flowStore)
	let canCreateGroup = $state({ val: false })
	setGroupEditorContext(groupEditor, canCreateGroup)

	setContext(
		'FlowGraphAssetContext',
		initFlowGraphAssetsCtx({ getModules: () => flowStore.val.value.modules })
	)

	// Add triggers context store
	const triggersState = $state(
		new Triggers(
			[
				{ type: 'webhook', path: '', isDraft: false },
				{ type: 'default_email', path: '', isDraft: false },
				...runnableTriggerDrafts(
					untrack(() => draftTriggersFromUrl ?? flowStore.val.draft_triggers)
				)
			],
			untrack(() => selectedTriggerIndexFromUrl),
			untrack(() => indicatorPath)
				? (drafts) => {
						if (drafts) flowStore.val.draft_triggers = drafts
						else delete flowStore.val.draft_triggers
					}
				: undefined
		)
	)

	setContext<TriggerContext>('TriggerContext', {
		triggersCount,
		simplifiedPoll,
		showCaptureHint,
		triggersState
	})

	export async function loadTriggers() {
		const path = deployedRowPath
		const workspace = opWorkspace
		if (!path || !workspace) return
		$triggersCount = await FlowService.getTriggersCountOfFlow({ workspace, path })

		await triggersState.fetchTriggers(triggersCount, workspace, path, true, $primaryScheduleStore)
	}

	function restoreFlow(next: typeof flowStore.val) {
		const previous = flowStore.val
		if (!next || next === previous) return
		const existing = new Set(collectFlowNodes(previous.value).map(({ module }) => module.id))
		flowStore.val = { ...$state.snapshot(next), draft_triggers: previous.draft_triggers }
		const restored = flowStore.val
		for (const { module } of collectFlowNodes(restored.value)) {
			if (existing.has(module.id) || flowStateStore.val[module.id]) continue
			loadFlowModuleState(module, opWorkspace)
				.then((state) => {
					if (flowStore.val === restored && !flowStateStore.val[module.id])
						flowStateStore.val[module.id] = state
				})
				.catch((error) => console.error('Error loading state for restored step', error))
		}
		const args = { ...previewArgsStore.val }
		for (const key of Object.keys(previous.schema?.properties ?? {})) {
			if (!Object.hasOwn(restored.schema?.properties ?? {}, key)) delete args[key]
		}
		previewArgsStore.val = withSchemaDefaults(args, restored.schema)
		const blank =
			!restored.value.modules.length && !session.hasInputs && !restored.value.chat_input_enabled
		if (blank && !session.isRunning) {
			session.selectRun(undefined)
			session.testThrough = undefined
		}
		selectionManager.selectId(blank ? FLOW_OVERVIEW_ID : 'Input', { openPanel: false })
	}

	function handleUndo() {
		restoreFlow(undo(history, flowStore.val))
	}

	function handleRedo() {
		restoreFlow(redo(history))
	}

	let flowBuilderRoot: HTMLDivElement | undefined = $state()

	function onKeyDown(event: KeyboardEvent) {
		if (welcome) return
		// Defer to anything that has explicitly grabbed focus — menus, modals,
		// drawers etc. live outside the flow root. Flow nodes aren't focusable,
		// so the unfocused default (activeElement === body) means "flow is the
		// canvas" and we should react.
		const active = document.activeElement
		if (active && active !== document.body && !flowBuilderRoot?.contains(active)) {
			return
		}

		let classes = event.target?.['className']
		if (
			(typeof classes === 'string' && classes.includes('inputarea')) ||
			active?.closest(
				`[contenteditable="true"], [role="combobox"], [role="tablist"], [role="radiogroup"], ${FLOW_POPUP_SELECTOR}`
			) ||
			['INPUT', 'TEXTAREA'].includes(document.activeElement?.tagName!)
		) {
			return
		}

		// Only lowercase single-char keys — named keys like `ArrowDown` must
		// stay PascalCase to match their switch cases.
		const key = event.key.length === 1 ? event.key.toLowerCase() : event.key
		// A run opened from Run history draws its own steps: undo and the arrows act on the draft's.
		if (session.viewing && key !== 's') return
		switch (key) {
			case 'z':
				if (event.ctrlKey || event.metaKey) {
					if (event.shiftKey) handleRedo()
					else handleUndo()
					event.preventDefault()
				}
				break
			case 's':
				// Shift excluded: the switch lowercases so Ctrl+Shift+S lands here
				// too, and swallowing it would steal the browser/OS shortcut.
				if ((event.ctrlKey || event.metaKey) && !event.shiftKey) {
					saveDraft()
					event.preventDefault()
				}
				break
			case 'ArrowDown': {
				if (!$insertButtonOpen) {
					let ids = generateIds()
					let idx = ids.indexOf(selectedIdStore!)
					if (idx > -1 && idx < ids.length - 1) {
						// Traversal, not a request to see any one panel: the ids list starts with
						// flow-level entries, and opening the modal mid-walk swallows the arrows.
						selectionManager.selectId(ids[idx + 1], { openPanel: false })
						event.preventDefault()
					}
				}
				break
			}
			case 'ArrowUp': {
				if (!$insertButtonOpen) {
					let ids = generateIds()
					let idx = ids.indexOf(selectedIdStore!)
					if (idx > 0 && idx < ids.length) {
						selectionManager.selectId(ids[idx - 1], { openPanel: false })
						event.preventDefault()
					}
				}
				break
			}
		}
	}

	const overlays = overlayStack()

	// A flow edited from a step of another flow opens in a drawer: only an overlay above the
	// ones this editor sits in covers it.
	function overlaysHoldingEditor(): number {
		let n = 0
		for (let el = flowBuilderRoot?.parentElement; el; el = el.parentElement) {
			if (el.matches('aside.drawer.open, [role="dialog"]')) n++
		}
		return n
	}

	// A chat takes these keys itself: its composer sends on them, its cards submit.
	const CHAT_SURFACES =
		'[data-session-composer], [data-composer-box], [role="region"][aria-label="AI chat"]'

	/** Whether a test shortcut is for this editor, not for what holds the focus or covers it. */
	function acceptsTestKeys(event: KeyboardEvent): boolean {
		if (welcome) return false
		const active = document.activeElement
		const headerTest =
			ownsPageHeader && active?.id === 'flow-editor-test-flow' && !active.closest('#flow-editor')
		if (!headerTest && active && active !== document.body && !flowBuilderRoot?.contains(active))
			return false
		if (overlays.val.length > overlaysHoldingEditor()) return false
		return !(
			event.target instanceof Element &&
			event.target.closest(
				`${CHAT_SURFACES}, [data-input-field-editor], [data-flow-runs-column], ${FLOW_POPUP_SELECTOR}`
			)
		)
	}

	// In the capture phase, and stopped there: a code editor in focus would otherwise keep the key
	// for itself, and the window's other handlers would act on it too.
	function onTestShortcut(event: KeyboardEvent) {
		if (event.key !== 'Enter' || !(event.metaKey || event.ctrlKey) || event.altKey) return
		// Without Shift the key tests what is open, which is the flow only when no step is.
		if (!event.shiftKey && !KEY_TESTS_FLOW_ON.includes(selectionManager.getSelectedId())) return
		if (!session.acceptsKeys(event)) return
		event.preventDefault()
		event.stopPropagation()
		if (event.repeat) return
		pressTestFlow({ session, selectionManager, flowStore })
	}

	function generateIds() {
		return [
			FLOW_OVERVIEW_ID,
			...(customUi.triggers !== false ? ['Trigger'] : []),
			...(flowStore.val.value.preprocessor_module ? ['preprocessor'] : []),
			'Input',
			...dfsApply(flowStore.val.value.modules, (module) => module.id),
			'Result',
			...(flowStore.val.value.failure_module ? ['failure'] : []),
			...(customUi.settingsPanel !== false ? ['settings-metadata'] : []),
			'constants'
		]
	}

	const showDetailsItem = !newFlow && savedFlow?.no_deployed !== true && !inSessionPane
	const showExtraDeployOptions = untrack(() => customUi).topBar?.extraDeployOptions != false
	const showForkItems = !untrack(() => newFlow) && !inSessionPane
	const showEditInFork =
		showForkItems && !isCloudHosted() && editInForkAllowed(opWorkspace, $userWorkspaces)

	// A function, so the hrefs follow `initialPath`, which the edit page sets once the draft loads.
	function dropdownItems(): DeployDropdownItem[] {
		const items: DeployDropdownItem[] = []
		if (!showExtraDeployOptions) return items
		// None of these belong to a session pane: each leaves the editor for a details page or
		// a new tab, which the session's own tabs already reach. The deploy button is then plain.
		if (showDetailsItem) {
			// Use the deployed path, not the live `$pathStore` — the latter
			// reflects local rename edits that haven't been deployed yet,
			// which would land the user on a 404 details page.
			items.push(
				detailsHref
					? { label: 'Exit & see details', href: detailsHref(initialPath) }
					: { label: 'Exit & see details', onClick: () => onDetails?.({ path: initialPath }) }
			)
		}

		if (showForkItems) {
			items.push({
				label: 'Fork',
				href: `/flows/add?template=${initialPath}`,
				hrefTarget: '_blank'
			})
		}

		if (showEditInFork) {
			items.push({
				label: editInForkLabel(opWorkspace, $userWorkspaces),
				onClick: () => openEditInFork('flow', initialPath, opWorkspace)
			})
		}
		return items
	}

	/** Deployed versions for the diff picker, newest first. Best-effort: losing the
	 *  list costs the picker, not the diff. */
	/** Throws: the drawer says so and lets the reader ask for the same page again. */
	async function fetchVersionPage(page: number) {
		const path = userDraftPath || initialPath
		if (!opWorkspace || !path) return undefined
		{
			const history = await FlowService.getFlowHistory({
				workspace: opWorkspace,
				path,
				page,
				perPage: VERSION_PAGE_SIZE
			})
			// Head is the version the payload beside this list came from, not whatever the
			// history now leads with: a deploy landing between the two fetches would
			// otherwise label the shown (older) value as the latest.
			const head = deployedVersionShown ?? history[0]?.id
			// No ordinal: the list arrives a page at a time, so a number counted within one
			// would rename versions as more load.
			return history.map((h) => {
				const detail = [
					h.created_by,
					h.created_at ? new Date(h.created_at).toLocaleString() : undefined,
					h.deployment_msg
				].filter(Boolean)
				const isHead = h.id === head
				return {
					id: String(h.id),
					label: `${h.id}${isHead ? ' · latest' : ''}`,
					subtitle: detail.length ? detail.join(' · ') : undefined,
					isHead
				}
			})
		}
	}

	/** The first page, best-effort: losing it costs the picker, not the diff. */
	async function deployedVersionOptions() {
		try {
			return await fetchVersionPage(1)
		} catch {
			return undefined
		}
	}

	/** Hands the drawer the next page each time the reader asks for one. The page number
	 *  belongs to this item's history, so it lives here — and only moves once a page has
	 *  actually arrived, or a failed request would skip it. */
	function moreVersionsLoader() {
		let loaded = 1
		return async () => {
			const page = await fetchVersionPage(loaded + 1)
			loaded += 1
			return page
		}
	}

	/** The opening this editor claimed last. A path change remounts this editor while the
	 *  drawer stays mounted, so its teardown hands that opening back rather than leaving
	 *  the drawer on the item the user left. */
	let lastOpening: number | undefined = undefined
	onDestroy(() => {
		if (lastOpening != null) diffDrawer?.abandonOpening(lastOpening)
	})

	export async function openDiffDrawer() {
		if (!savedFlow) return
		// The fetches below are awaited, so a reopen (or a path change, which remounts
		// this editor but not the drawer) while they run must not have the older one
		// land last. The drawer counts the openings for that reason.
		const opening = diffDrawer?.beginOpening()
		lastOpening = opening
		if (opening == null) return
		await syncWithDeployed(opening)
		const currentDraftTriggers = structuredClone(triggersState.getDraftTriggersSnapshot())
		// Blanking the drawer belongs to the opening that will fill it.
		if (!diffDrawer?.ownsOpening(opening)) return
		diffDrawer.openDrawer(opening)
		const currentFlow = flowStore.val
		const versions = await deployedVersionOptions()
		if (!diffDrawer?.ownsOpening(opening)) return
		diffDrawer.setDiff(
			{
				mode: 'normal',
				deployed: deployedValue ?? savedFlow,
				deployedLabel,
				versions,
				loadMoreVersions: moreVersionsLoader(),
				onTakeLatest,
				draftBase: draftBaseVersion,
				deployedHead: deployedVersionShown != null ? String(deployedVersionShown) : undefined,
				loadVersion: (id) =>
					FlowService.getFlowVersion({
						workspace: opWorkspace!,
						version: Number(id)
					}),
				current: {
					...currentFlow,
					path: $pathStore,
					draft_triggers: currentDraftTriggers
				},
				aiReview: opWorkspace
					? { workspaceId: opWorkspace, kind: 'flow', path: $pathStore }
					: undefined
			},
			opening
		)
	}

	let flowCopilotContext: FlowCopilotContext = $state({
		shouldUpdatePropertyType: writable<{
			[key: string]: 'static' | 'javascript' | undefined
		}>({}),
		exprsToSet: writable<{
			[key: string]: InputTransform | any | undefined
		}>({}),
		generatedExprs: writable<{
			[key: string]: string | undefined
		}>({}),
		stepInputsLoading: writable<boolean>(false)
	})

	setContext('FlowCopilotContext', flowCopilotContext)

	// The header's action buttons render under the page header, not under this component, so the
	// contexts they look up have to travel with them. Read back here, after every setContext above.
	const headerContexts = new Map<any, any>([
		['FlowEditorContext', getContext('FlowEditorContext')],
		['TriggerContext', getContext('TriggerContext')],
		['FlowGraphAssetContext', getContext('FlowGraphAssetContext')],
		['FlowCopilotContext', flowCopilotContext],
		['customUi', customUi]
	])

	let renderCount = $state(0)

	let jsonViewerDrawer: Drawer | undefined = $state(undefined)
	let yamlEditorDrawer: Drawer | undefined = $state(undefined)
	let flowHistory: FlowHistory | undefined = $state(undefined)

	let baseMenuItems: Item[] = $state([])

	const mod = isMac() ? '⌘' : 'Ctrl+'

	function getMoreItems(): Item[] {
		const leadingItems = [
			...diffMenuItems,
			...(ownsPageHeader
				? [
						{
							displayName: 'Share',
							icon: UserPlus,
							disabled: neverDeployed,
							action: openShare
						}
					]
				: []),
			...baseMenuItems,
			{ displayName: 'Flow variables', icon: DollarSign, action: () => select('constants') },
			{ displayName: 'Error handler', icon: CircleAlert, action: () => select('failure') },
			{ displayName: 'Add note', icon: StickyNote, action: () => flowEditor?.placeNote() }
		]
		return [
			...leadingItems,
			{
				displayName: 'Undo',
				icon: Undo,
				action: () => handleUndo(),
				disabled: $history.index === 0,
				shortcut: `${mod}Z`,
				separatorTop: leadingItems.length > 0
			},
			{
				displayName: 'Redo',
				icon: Redo,
				action: () => handleRedo(),
				disabled: $history.index === $history.history.length - 1,
				shortcut: `${mod}⇧Z`
			},
			{
				displayName: 'Download recording of this run',
				icon: Disc,
				action: () => downloadRunRecording(),
				disabled: session.job?.type !== 'CompletedJob' || downloadingRecording
			},
			// Before the first deploy the item edits the flow, and the create sends it.
			muteErrorHandlerMenuItem({
				kind: 'flow',
				deployed: !!deployedRowPath,
				muted: deployedRowPath ? deployedItem.muted : !!editedFlow().ws_error_handler_muted,
				hasEnterpriseLicense: !!$enterpriseLicense,
				onToggle: () => {
					if (deployedRowPath) deployedItem.toggle()
					else editedFlow().ws_error_handler_muted = !editedFlow().ws_error_handler_muted
				}
			})
		]
	}
	let downloadingRecording = $state(false)
	async function downloadRunRecording() {
		const run = session.job
		if (run?.type !== 'CompletedJob' || !opWorkspace || downloadingRecording) return
		downloadingRecording = true
		try {
			const { recording, missing } = await flowRunRecording(
				opWorkspace,
				run.id,
				session.recordingMetadata.get(run.id),
				session.inputSchemas.get(run.id)
			)
			const name = recording.flow_path.replace(/\//g, '-')
			downloadRecordingJson(recording, name ? `flow-recording-${name}` : 'flow-recording')
			if (missing.length) {
				sendUserToast(`Recording downloaded without the original ${missing.join(' or ')}.`)
			}
		} catch (e: any) {
			sendUserToast('Could not build the recording', true, undefined, e?.toString())
		} finally {
			downloadingRecording = false
		}
	}
	const editedFlow = () => flowStore.val as ExtendedOpenFlow
	const deployedItem = useDeployedItem(
		'flow',
		() => opWorkspace,
		() => deployedRowPath
	)

	function onCustomUiChange(
		customUi: FlowBuilderWhitelabelCustomUi | undefined,
		hasAiDiff: boolean
	) {
		baseMenuItems = [
			...(customUi?.topBar?.history != false
				? [
						{
							displayName: 'Deployment History',
							icon: HistoryIcon,
							action: () => {
								flowHistory?.open()
							},
							disabled: newFlow
						}
					]
				: []),
			...(customUi?.topBar?.export != false
				? [
						{
							displayName: 'Export',
							icon: FileJson,
							action: () => jsonViewerDrawer?.openDrawer()
						},
						{
							displayName: 'Edit in YAML',
							icon: FileJson,
							action: () => yamlEditorDrawer?.openDrawer(),
							disabled: hasAiDiff
						}
					]
				: []),
			...(customUi?.topBar?.settings != false && customUi?.settingsPanel !== false
				? [
						{
							displayName: 'Flow settings',
							icon: Settings,
							action: () => {
								select('settings-metadata')
							}
						}
					]
				: [])
		]
	}

	function handleDeployTrigger(_trigger: Trigger) {}

	let forceTestTab: Record<string, boolean> = $state({})
	let highlightArg: Record<string, string | undefined> = $state({})

	$effect.pre(() => {
		initialPathStore.set(initialPath)
	})
	$effect.pre(() => {
		setContext('customUi', customUi)
	})
	$effect.pre(() => {
		if (flowStore.val || selectedIdStore) {
			readFieldsRecursively(flowStore.val)
		}
	})
	// Sync `$pathStore` from the loaded flow: its staged `draft_path` when the
	// draft has one, else its `path`. Seeding from `path` alone would make the
	// effect below drop a staged move on every reload, and deploy would then
	// create at a taken path. Only `flowStore.val.path` is tracked, so popover
	// edits that go straight to `$pathStore` aren't overwritten.
	$effect.pre(() => {
		// `flowStore.val` is typed `OpenFlow` here but `initFlow` actually puts a
		// `Flow` (with `path`) in it.
		const flow = flowStore.val as (Flow & { draft_path?: string }) | undefined
		const p = flow?.path
		if (p) untrack(() => ($pathStore = flow?.draft_path || p))
	})

	// Persist the user-typed path into the draft JSON as `draft_path`
	// when it differs from the deployed/seeded `flow.path`. The Path
	// widget binds `$pathStore` one-way to the popover input — without
	// this, the friendly auto-name on `/flows/add` and any in-place
	// rename never reach the autosaved Flow, so the home-list draft row
	// kept showing the autogenerated `u/{user}/draft_{uuid}` slot. Drop
	// the field once it matches the baseline again so it doesn't
	// linger after a revert; deploy clears the whole draft, so the
	// field naturally disappears post-deploy too.
	$effect(() => {
		const typed = $pathStore
		const baseline = (flowStore.val as Flow | undefined)?.path ?? ''
		const flow = flowStore.val as (Flow & { draft_path?: string }) | undefined
		if (!flow) return
		untrack(() => {
			if (typed && typed !== baseline) {
				flow.draft_path = typed
			} else if (flow.draft_path !== undefined) {
				delete (flow as any).draft_path
			}
		})
	})

	$effect.pre(() => {
		selectedId && untrack(() => select(openingSelection(selectedId)))
	})
	$effect.pre(() => {
		if (!opWorkspace) return
		if (deployedRowPath) {
			untrack(() => loadTriggers())
		} else {
			// A pending name may belong to a different flow. Its trigger counts
			// must come from this draft alone until the first deploy.
			$triggersCount = undefined
			for (const { type, isDraft } of triggersState.triggers) {
				if (isDraft) updateTriggersCount(triggersCount, type, 'add')
			}
		}
	})
	$effect.pre(() => {
		const hasAiDiff = review?.hasPendingChanges ?? false
		customUi && untrack(() => onCustomUiChange(customUi, hasAiDiff))
	})

	/** Called by the edit route once the flow is loaded. Nothing is loaded per step: a step shows
	 *  what it did in the run on screen. */
	export async function loadFlowState() {}

	let stepHistoryLoader = new StepHistoryLoader(
		untrack(() => loadedFromHistoryFromUrl)?.stepsState ?? {},
		untrack(() => loadedFromHistoryFromUrl)?.flowJobInitial,
		undefined,
		untrack(() => noInitial)
	)
	setStepHistoryLoaderContext(stepHistoryLoader)

	const session = new FlowTestSession({
		flowStore: untrack(() => flowStore),
		flowStateStore: untrack(() => flowStateStore),
		previewArgs: previewArgsStore,
		pathStore,
		executionCount,
		modulesTestStates,
		stepHistoryLoader,
		workspace: () => opWorkspace,
		actingUser: () => actingUser,
		onTestJob: (e) => onTestJob?.(e),
		acceptsKeys: acceptsTestKeys
	})
	setFlowTestSession(session)
	const welcome = $derived(
		ownsPageHeader &&
			newFlow &&
			!loadedFromDraft &&
			!openedEditor &&
			selectedIdStore === FLOW_OVERVIEW_ID &&
			!showingReview &&
			!session.runId &&
			!session.isRunning &&
			!session.hasInputs &&
			!flowStore.val.value.chat_input_enabled &&
			!flowStore.val.value.modules.length &&
			!flowStore.val.value.failure_module &&
			!flowStore.val.value.preprocessor_module &&
			!flowStore.val.draft_triggers?.length
	)
	// A new draft gets default email and webhook entries, even before a trigger is configured.
	const manualStart = $derived(
		!welcome &&
			neverDeployed &&
			customUi?.triggers !== false &&
			(!$triggerLock || !$scheduleLock) &&
			!flowStore.val.value.chat_input_enabled &&
			!flowStore.val.value.preprocessor_module &&
			!isTriggerStep(flowStore.val.value.modules?.[0]) &&
			!triggersState.triggers.some(
				(trigger) => trigger.isDraft || !!trigger.path || !!trigger.draftConfig
			) &&
			!flowStore.val.draft_triggers?.length
	)
	const compactSummary = $derived(
		barWidth > 0 && barWidth < 420 && !emptyString(flowStore.val.summary)
	)
	const emptySummary = $derived(
		!neverDeployed
			? 'Add a summary...'
			: !welcome && barWidth > 0 && barWidth < 350
				? 'Name flow'
				: 'Name your flow'
	)
	headerContexts.set(FLOW_TEST_SESSION_KEY, session)

	export function setLoadedFromHistory(
		loadedFromHistoryUrl:
			| {
					flowJobInitial: boolean | undefined
					stepsState: Record<string, stepState>
			  }
			| undefined
	) {
		if (!loadedFromHistoryUrl) {
			return
		}

		stepHistoryLoader.setFlowJobInitial(loadedFromHistoryUrl.flowJobInitial)
		stepHistoryLoader.stepStates = loadedFromHistoryUrl.stepsState
	}
</script>

<HostWindow onkeydown={onKeyDown} onkeydowncapture={onTestShortcut} />

{@render children?.()}

{#if offersSharing}
	<ShareDialog bind:this={shareDialog} />
	<FirstDeployDialog bind:this={firstDeployDialog} />
{/if}

<DeployOnBehalfOfDialog
	kind="flow"
	bind:open={deployDialogOpen}
	bind:message={deployDialogMsg}
	bind:email={flowStore.val.on_behalf_of_email}
	bind:permissionedAs={flowStore.val.on_behalf_of}
	savedEmail={neverDeployed ? undefined : $savedOnBehalfOfEmail}
	savedPermissionedAs={neverDeployed ? undefined : $savedOnBehalfOfPermissionedAs}
	isNew={neverDeployed}
	folderDefault={folderDefault.value}
	folderDefaultLoading={folderDefault.loading}
	targetWorkspace={opWorkspace ?? ''}
	onConfirmed={() => deployFlow(deployDialogMsg)}
/>

<DeployOverrideConfirmationModal
	{deployedBy}
	{confirmCallback}
	bind:open
	{diffDrawer}
	claimOpening={() => (lastOpening = diffDrawer?.beginOpening())}
	bind:deployedValue
	currentValue={flowStore.val}
/>

<DraftChangesConfirmationModal
	bind:open={draftChangesModalOpen}
	flowSchema={flowStore.val.schema}
	flowRunAs={flowStore.val.on_behalf_of}
	flowRunAsEmail={flowStore.val.on_behalf_of_email}
	destination={$pathStore}
	draftTriggers={triggersState.runnableDrafts}
	{draftAgents}
	{agentCanWrite}
	{agentRefusal}
	isFlow={true}
	on:canceled={() => {
		draftChangesModalOpen = false
	}}
	on:confirmed={handleDraftChangesConfirmed}
/>

<FlowTestSessionHost {session} />

{#key renderCount}
	{#if editRights.roleCanAuthor('flow')}
		{#if $pathStore}
			<FlowHistory bind:this={flowHistory} path={$pathStore} {onHistoryRestore} />
		{/if}
		<FlowYamlEditor bind:drawer={yamlEditorDrawer} />
		<FlowImportExportMenu bind:drawer={jsonViewerDrawer} />
		<ScriptEditorDrawer bind:this={$scriptEditorDrawer} />
		<WorkspaceScriptSettingsDrawer bind:this={$workspaceScriptSettingsDrawer} />
		<FlowEditorDrawer bind:this={$flowEditorDrawer} />

		<div bind:this={flowBuilderRoot} class="flex flex-col h-full">
			{#if ownsPageHeader}
				<!-- The editor's own top bar is the page header on this route: its breadcrumb and
				     summary are the header's, and its buttons are the header's actions. -->
				<!-- `separator="none"`: the canvas right below the bar draws its own top line, and the
				     bar's edge would be a second one on top of it. -->
				<PageHeaderContent
					item={{
						// Frozen while the rename popover is open so the trail holds still as the user types.
						kind: 'flow',
						path: pathSnapshot ?? $pathStore,
						draftLabel: unnamedDraft ? 'Draft' : undefined,
						summary: flowStore.val.summary || (unnamedDraft ? emptySummary : undefined),
						summaryContent: flowSummary,
						compactSummary,
						// Gated like the summary's own editor: a host that allows neither field keeps the
						// band's segment, which copies the path.
						pathTrigger:
							customUi?.topBar?.editablePath != false || customUi?.topBar?.editableSummary != false
								? flowPathTrigger
								: undefined
					}}
					actions={flowHeaderActions}
					afterName={neverDeployed && !unnamedDraft ? draftMark : undefined}
					sessionSource={headerSessionOpen}
					actionFolds={3}
					contexts={headerContexts}
					separator="none"
				/>
			{:else}
				<!-- Nav between steps-->
				<div
					bind:clientWidth={topbarWidth}
					class="justify-between flex flex-row items-center pl-2 pr-4 space-x-4 scrollbar-hidden overflow-x-auto h-full relative {condensedHeader
						? 'max-h-9'
						: 'max-h-12'}"
				>
					<div class="flex flex-row items-center gap-2 min-w-0">
						{#if customUi?.topBar?.path != false}
							<div class="min-w-0 overflow-hidden">
								<EditorHeader
									bind:summary={flowStore.val.summary}
									summaryPlaceholder={inSessionPane ? emptySummary : undefined}
									bind:path={$pathStore}
									savedPath={initialPath}
									onBehalfOfEmail={$savedOnBehalfOfEmail}
									summaryEditable={customUi?.topBar?.editableSummary != false}
									pathEditable={customUi?.topBar?.editablePath != false}
									hidePath={condensedHeader}
									workspaceId={autosaveWorkspace}
									onNavigate={(item) => onNavigate?.(item)}
								/>
							</div>
						{/if}
						{#if opWorkspace && indicatorPath !== undefined}
							<AutosaveIndicator
								compact={compactTopbar}
								workspace={opWorkspace}
								itemKind="flow"
								path={indicatorPath}
								draftOnly={neverDeployed}
								{onResetToDeployed}
								{loadedFromDraft}
								{othersDraftsCount}
								{onOpenOthersDrafts}
							/>
						{/if}
					</div>
					<div class="flex flex-row gap-2 items-center shrink-0">
						{#if $enterpriseLicense && !newFlow && !inSessionPane}
							<Awareness />
						{/if}
						{@render flowMenu()}
						{#if review && showingReview}
							<FlowChangesReview bind:this={reviewMenu} {review} compact={compactTopbar} />
						{:else if diffEnabled && !diffInMenu}
							<!-- A disabled <button> fires no pointer events, so a title/tooltip on
						     it never shows on hover. pointer-events-none on the button lets the
						     hover reach this titled wrapper instead. -->
							<div title={diffTitle} class={diffDisabled ? 'flex cursor-not-allowed' : 'flex'}>
								<Button
									variant="default"
									unifiedSize={headerBtnSize}
									on:click={() => openDiffDrawer()}
									disabled={diffDisabled}
									btnClasses={diffDisabled ? 'pointer-events-none' : undefined}
									title={diffTitle}
									startIcon={{ icon: DiffIcon }}
								>
									Diff
								</Button>
							</div>
						{/if}
						{#if !compactTopbar}
							{@render testFlowButton()}
						{/if}

						{#if offersSharing && !neverDeployed}
							<ShareButton
								deployed={!neverDeployed}
								iconOnly={compactTopbar}
								unifiedSize={headerBtnSize}
								onclick={openShare}
							/>
						{/if}
						<DeployButton
							bind:this={deployButton}
							variant="default"
							reviewFirst={offersSharing && neverDeployed}
							compact={inSessionPane && barWidth < 390}
							on:save={async ({ detail }) => await handleSaveFlow(detail)}
							{loading}
							{loadingSave}
							unifiedSize={headerBtnSize}
							{dropdownItems}
						/>
					</div>
				</div>
			{/if}

			<!-- The summary's editor again, hung off the band's path segment so it opens under the
			     path, with the cursor in the path field. `bind:` cannot be spread, so the slots are
			     written out twice; both instances bind the same ones and only one is ever open. -->
			{#snippet flowPathTrigger(pathLabel: Snippet, triggerClass: string)}
				<!-- Gated the way the script editor gates its own, `{:else}` included: this renders from
				     the band's tree, which outlives what it reads here by a flush, and the band has
				     already given up its own segment by the time this decides. -->
				{#if flowStore?.val}
					<PathEditPopover
						label={pathLabel}
						{triggerClass}
						focusField="path"
						bind:summary={flowStore.val.summary}
						summaryEditable={customUi?.topBar?.editableSummary != false}
						pathEditable={customUi?.topBar?.editablePath != false}
						bind:path={$pathStore}
						bind:snapshotPath={pathSnapshot}
						savedPath={initialPath}
						kind="flow"
						onBehalfOfEmail={$savedOnBehalfOfEmail}
						workspaceId={autosaveWorkspace}
					/>
				{:else}
					<span class={triggerClass}>{@render pathLabel()}</span>
				{/if}
			{/snippet}

			{#snippet draftMark()}
				<span class="hidden sm:flex"><Badge small color="indigo">Draft only</Badge></span>
			{/snippet}

			{#snippet flowSummary()}
				<!-- Not edited in place: clicking the name opens the summary and the path together, so
				     the band reads as a name rather than a form. `title` for one it truncates. -->
				<div class="flex items-center gap-1 min-w-0">
					{#snippet summaryText()}
						<span
							class="min-w-0 text-xs {compactSummary && barWidth >= 350
								? 'line-clamp-2 break-words leading-4'
								: 'truncate'} {emptyString(flowStore.val.summary)
								? 'text-tertiary italic font-normal'
								: 'font-medium text-emphasis'}"
							title={flowStore.val.summary}
							>{emptyString(flowStore.val.summary) ? emptySummary : flowStore.val.summary}</span
						>
					{/snippet}
					{#if customUi?.topBar?.editablePath != false || customUi?.topBar?.editableSummary != false}
						<PathEditPopover
							label={summaryText}
							bind:summary={flowStore.val.summary}
							summaryEditable={customUi?.topBar?.editableSummary != false}
							pathEditable={customUi?.topBar?.editablePath != false}
							bind:path={$pathStore}
							bind:snapshotPath={pathSnapshot}
							savedPath={initialPath}
							kind="flow"
							onBehalfOfEmail={$savedOnBehalfOfEmail}
							workspaceId={autosaveWorkspace}
						/>
					{:else}
						{@render summaryText()}
					{/if}
				</div>
			{/snippet}

			{#snippet flowMenu()}
				<!-- Wide enough for "Unmute workspace error handler" next to its ⓘ. -->
				<Dropdown
					items={getMoreItems}
					customWidth={280}
					triggerLabel="More flow actions"
					class="justify-center rounded-md hover:bg-surface-hover focus-visible:bg-surface-hover {headerBtnSize ===
					'sm'
						? 'size-7'
						: 'size-8'}"
				>
					{#snippet buttonReplacement()}
						<EllipsisVertical size={headerBtnSize === 'sm' ? 14 : 16} />
					{/snippet}
				</Dropdown>
			{/snippet}

			{#snippet flowHeaderActions()}
				<!-- Saving state, the autosave toggle and other people's drafts: the editor's own
					     bar carries them beside the path, so the header has to carry them when it owns
					     the bar — without them a full-page editor saves with no word either way. -->
				{#if opWorkspace && indicatorPath !== undefined}
					<AutosaveIndicator
						compact={compactTopbar}
						reserveLabel={!welcome}
						workspace={opWorkspace}
						itemKind="flow"
						path={indicatorPath}
						draftOnly={neverDeployed}
						{onResetToDeployed}
						{loadedFromDraft}
						{othersDraftsCount}
						{onOpenOthersDrafts}
					/>
				{/if}
				{#if $enterpriseLicense && !newFlow && !inSessionPane}
					<Awareness />
				{/if}
				{@render flowMenu()}
				{#if !welcome}
					{#if review && showingReview && !tightTopbar}
						<FlowChangesReview
							bind:this={reviewMenu}
							{review}
							compact={compactTopbar || phoneTopbar}
						/>
					{:else if diffEnabled && !diffInMenu}
						<!-- A disabled <button> fires no pointer events, so a title/tooltip on
						     it never shows on hover. pointer-events-none on the button lets the
						     hover reach this titled wrapper instead. -->
						<div title={diffTitle} class={diffDisabled ? 'flex cursor-not-allowed' : 'flex'}>
							<Button
								variant="default"
								unifiedSize={headerBtnSize}
								on:click={() => openDiffDrawer()}
								disabled={diffDisabled}
								btnClasses={diffDisabled ? 'pointer-events-none' : undefined}
								title={diffTitle}
								startIcon={{ icon: DiffIcon }}
							>
								Diff
							</Button>
						</div>
					{/if}
					{#if !compactTopbar && !phoneTopbar}
						{@render testFlowButton()}
					{/if}

					{#if !tightTopbar}
						<OpenInSessionButton source={headerSessionOpen} />
					{/if}
					{#if !phoneTopbar && !neverDeployed}
						<ShareButton
							deployed={!neverDeployed}
							iconOnly={compactTopbar}
							unifiedSize={headerBtnSize}
							onclick={openShare}
						/>
					{/if}
					<DeployButton
						bind:this={deployButton}
						variant="default"
						reviewFirst={offersSharing && neverDeployed}
						compact={phoneTopbar}
						on:save={async ({ detail }) => await handleSaveFlow(detail)}
						{loading}
						{loadingSave}
						unifiedSize={headerBtnSize}
						{dropdownItems}
					/>
				{/if}
			{/snippet}

			<!-- Rendered either inline in the top bar (wide) or as a graph overlay. The two
			     conditions are exact complements: testing the flow is reachable at every width. -->
			{#snippet testFlowButton()}
				{#if tightTopbar}
					{#if review && showingReview}
						<FlowChangesReview bind:this={reviewMenu} {review} compact />
					{/if}
					<OpenInSessionButton source={headerSessionOpen} />
				{/if}
				<TestFlowButton unifiedSize={headerBtnSize} disabled={loading} {barWidth} />
			{/snippet}
			<!-- metadata -->
			{#if flowStateStore.val}
				<FlowEditor
					bind:this={flowEditor}
					graphOverlay={compactTopbar || phoneTopbar ? testFlowButton : undefined}
					{disabledFlowInputs}
					disableAi={disableAi || customUi?.stepInputs?.ai == false}
					disableSettings={customUi?.settingsPanel === false}
					modalPanel={ownsPageHeader || inSessionPane}
					{loading}
					on:reload={() => {
						renderCount += 1
					}}
					{newFlow}
					on:applyArgs={(ev) => {
						if (ev.detail.kind === 'preprocessor') {
							stepsInputArgs.setStepArgs('preprocessor', ev.detail.args ?? {})
							selectionManager.selectId('preprocessor')
						}
					}}
					{savedFlow}
					onDeployTrigger={handleDeployTrigger}
					onEditInput={(moduleId, key) => {
						selectionManager.selectId(moduleId, { openPanel: true })
						// Use new prop-based system
						forceTestTab[moduleId] = true
						highlightArg[moduleId] = key
						// Reset the force flag after a short delay to allow re-triggering
						setTimeout(() => {
							forceTestTab[moduleId] = false
							highlightArg[moduleId] = undefined
						}, 500)
					}}
					{forceTestTab}
					{highlightArg}
					{showFlowAiButton}
					{sessionOpen}
					onOpenPreview={() => select(FLOW_OVERVIEW_ID)}
					localModuleStates={session.moduleStates}
					showJobStatus={!!session.runId}
					testModuleStates={modulesTestStates}
					isOwner={session.isOwner}
					onTestFlow={(conversationId) => session.testFlow({ conversationId })}
					job={session.job}
					suspendStatus={session.suspendStatus}
					onDelete={(id) => {
						delete session.moduleStates[id]
						delete modulesTestStates.states[id]
					}}
				/>
			{:else}
				<CenteredPage>Loading...</CenteredPage>
			{/if}
		</div>
	{:else}
		<div class="h-full w-full center-center text-sm text-secondary">
			Flow builder not available to operators
		</div>
	{/if}
{/key}

<FlowAssetsHandler
	modules={flowStore.val.value.modules}
	enableParser
	enableDbExplore
	enablePathScriptAndFlowAssets
/>
