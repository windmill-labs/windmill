import type { Flow, Job, OpenFlow } from '$lib/gen'
import type { History } from '$lib/history.svelte'
import type { Writable } from 'svelte/store'
import type ScriptEditorDrawer from './content/ScriptEditorDrawer.svelte'
import type WorkspaceScriptSettingsDrawer from './content/WorkspaceScriptSettingsDrawer.svelte'
import type FlowEditorDrawer from './content/FlowEditorDrawer.svelte'
import type { FlowState } from './flowState'
import type { FlowBuilderWhitelabelCustomUi } from '../custom_ui'
import type Editor from '../Editor.svelte'
import type SimpleEditor from '../SimpleEditor.svelte'
import type { StateStore } from '$lib/utils'
import type { StepsInputArgs } from './stepsInputArgs.svelte'
import type { Asset, AssetWithAccessType } from '../assets/lib'
import type S3FilePicker from '../S3FilePicker.svelte'
import type ResourceEditorDrawer from '../ResourceEditorDrawer.svelte'
import type { ModulesTestStates } from '../modulesTest.svelte'
import type { ButtonProp } from '$lib/components/diffEditorTypes'

import type { SelectionManager } from '../graph/selectionUtils.svelte'
import type { FlowPanelPreference } from './panelPlacement'
import type { InferAssetsSqlQueryDetails } from '$lib/infer'

export type FlowInput = Record<
	string,
	{
		flowStepWarnings?: Record<
			string,
			{
				message: string
				type: 'error' | 'warning'
			}
		>
	}
>

// Extended OpenFlow with additional properties not in the core spec
export type ExtendedOpenFlow = OpenFlow & {
	tag?: string
	ws_error_handler_muted?: boolean
	dedicated_worker?: boolean
	visible_to_runner_only?: boolean
	on_behalf_of_email?: string
	on_behalf_of?: string
	job_token_scopes?: string[] | null
}

export type FlowInputSourceRequest =
	| { action: 'fill' | 'import'; payloadData?: Record<string, any> }
	| { action: 'schema' }
	| { action: 'values' }

export type FlowInputEditorState = FlowInputSourceRequest | { action: 'add' } | undefined

export type CurrentEditor =
	| ((
			| {
					type: 'script'
					editor: Editor
					showDiffMode: () => void
					hideDiffMode: () => void
					diffMode: boolean
					lastDeployedCode: string | undefined
					setDiffOriginal?: (code: string) => void
					setDiffButtons?: (buttons: ButtonProp[]) => void
			  }
			| { type: 'iterator'; editor: SimpleEditor }
	  ) & {
			stepId: string
	  })
	| undefined

export type FlowEditorContext = {
	overview?: {
		deployed: () => boolean
		deployedFlow: () => Partial<Flow> | undefined
		version: () => number | undefined
		draftBase: () => string | undefined
		compare: () => void
		canCompare: () => boolean
		// The flow's page only: what its next runs start with, besides the inputs.
		runOptions?: { summary: () => string | undefined; edit: () => void }
		/** The flow's page only: called when the Inputs form's values change. */
		inputsChanged?: () => void
	}
	start?: {
		prompt: string
		exampleHint?: string
		welcome: () => boolean
		manual: () => boolean
		canAddInput: () => boolean
		openEditor: () => void
		openPicker?: () => void
		aiSource: () => import('../sessions/OpenInSessionButton.svelte').OpenInSessionSource | undefined
	}
	selectionManager: SelectionManager
	currentEditor: Writable<CurrentEditor>
	previewArgs: StateStore<Record<string, any>>
	scriptEditorDrawer: Writable<ScriptEditorDrawer | undefined>
	workspaceScriptSettingsDrawer: Writable<WorkspaceScriptSettingsDrawer | undefined>
	flowEditorDrawer: Writable<FlowEditorDrawer | undefined>
	history: History<OpenFlow>
	pathStore: Writable<string>
	flowStore: StateStore<ExtendedOpenFlow>
	flowInputEditorState: Writable<FlowInputEditorState>
	flowStateStore: StateStore<FlowState>
	stepsInputArgs: StepsInputArgs
	saveDraft: () => void
	initialPathStore: Writable<string>
	fakeInitialPath: string
	flowInputsStore: Writable<FlowInput>
	customUi: FlowBuilderWhitelabelCustomUi
	insertButtonOpen: Writable<boolean>
	executionCount: Writable<number>
	modulesTestStates: ModulesTestStates
	outputPickerOpenFns: Record<string, () => void>
	savedOnBehalfOfEmail: Writable<string | undefined>
	savedOnBehalfOfPermissionedAs: Writable<string | undefined>
	// Only set by the local dev page (Dev.svelte): path -> temp-storage hash of
	// locally-edited workspace scripts, passed as temp_script_refs on preview
	// runs so relative imports resolve from local (not-yet-deployed) content
	devTempScriptRefs?: () => Record<string, string> | undefined
	// The workspace this editor operates on (deploy/save target). Differs from
	// $workspaceStore inside a fork-scoped session; worker-tag pickers read it so
	// their tag list and availability match the deploy target. Getter for reactivity.
	opWorkspace?: () => string | undefined
	// Where the deployed flow is, which a path change in its settings moves it from on deploy.
	// Undefined before the first deploy. Getter for reactivity.
	deployedPath?: () => string | undefined
	// The agent whose editor hosts this flow, when one does. An agent editor hosts its flow under
	// that agent's own path, so `pathStore` alone cannot say whether a step belongs to a flow or to
	// an agent being edited — a flow and a resource may share a path string.
	agentEditorHost?: () => string | undefined
	// Set by the flow's own page, which hosts these panels for the deployed flow: nothing in it is
	// edited, and what the editor calls a test is a run there.
	detailPage?: boolean
}

export type FlowGraphAssetContext = StateStore<{
	selectedAsset: Asset | undefined
	// The workspace asset explore controls (DB manager, S3/volume picker, resource
	// editor) act on — the flow's acting workspace in an AI session, else the nav
	// workspace. Set by FlowAssetsHandler.
	workspace: string | undefined
	s3FilePicker: S3FilePicker | undefined
	resourceEditorDrawer: ResourceEditorDrawer | undefined
	// Maps resource paths to their metadata. undefined is for error
	resourceMetadataCache: Record<string, { resource_type?: string } | undefined>
	additionalAssetsMap: Record<string, AssetWithAccessType[]>
	computeAssetsCount: (asset: Asset) => number
	sqlQueries: Record<string, InferAssetsSqlQueryDetails[] | undefined>
}>

export type OutputViewerJob =
	| ((
			| Job
			| {
					id: string
					result: unknown
					type: 'CompletedJob'
					workspace_id: string
					success: boolean
			  }
	  ) & { result_stream?: string; result?: unknown })
	| undefined

/** Set by FlowEditor so a panel's card header can host the panel's own chrome inline.
 *  A mounted host calls `claim` (keeping the returned unregister for teardown), which
 *  hides FlowEditor's fallback strip. */
export type FlowPanelDetachContext = {
	claim: (historyHost?: HTMLDivElement) => () => void
	/** True while the detached modal is open. Its chrome lives in the panel's card header,
	 *  so the modal draws no header of its own. */
	modalOpen: () => boolean
	close: () => void
	/** False for whitelabel embeds that keep the classic always-docked pane — they get no
	 *  panel-position control at all, in the graph or anywhere else. */
	enabled: () => boolean
	/** The Auto/Attached/Detached choice, picked from the graph's control bar. Distinct
	 *  from where the panel currently is: `auto` resolves against the editor's width. */
	preference: () => FlowPanelPreference
	setPreference: (preference: FlowPanelPreference) => void
}
