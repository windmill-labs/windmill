<script lang="ts">
	import type { CodeSource } from '$lib/components/copilot/chat/context'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import { refreshStateStore } from '$lib/svelte5Utils.svelte'
	import Tab from '$lib/components/common/tabs/Tab.svelte'
	import Tabs from '$lib/components/common/tabs/Tabs.svelte'
	import StepSettingsBadges from './StepSettingsBadges.svelte'
	import Editor from '$lib/components/Editor.svelte'
	import EditorBar, {
		EDITOR_BAR_WIDTH_THRESHOLD,
		EDITOR_BAR_HELPERS_INLINE_THRESHOLD
	} from '$lib/components/EditorBar.svelte'
	import ModulePreviewForm from '$lib/components/ModulePreviewForm.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import { createScriptFromInlineScript, fork } from '$lib/components/flows/flowStateUtils.svelte'

	import type { FlowModule, FlowModuleValue, RawScript, ScriptLang } from '$lib/gen'
	import FlowCard from '../common/FlowCard.svelte'
	import { nextMock } from '../flowMock'
	import FlowModuleHeader from './FlowModuleHeader.svelte'
	import FlowModuleWorkerTagSelect from './FlowModuleWorkerTagSelect.svelte'
	import { getLatestHashForScript, scriptLangToEditorLang } from '$lib/scripts'
	import PropPickerWrapper from '../propPicker/PropPickerWrapper.svelte'
	import { getContext, tick, untrack } from 'svelte'
	import type { FlowEditorContext, FlowGraphAssetContext } from '../types'
	import FlowModuleScript from './FlowModuleScript.svelte'
	import { hubStepDescription } from '../hubStepDescription'
	import { useHubPicks } from '$lib/hubPicks'
	import FlowRunSettings from './FlowRunSettings.svelte'
	import { getFailureStepPropPicker, getStepPropPicker } from '../previousResults'
	import { deepEqual } from 'fast-equals'
	import Section from '$lib/components/Section.svelte'
	import SecondsInput from '$lib/components/common/seconds/SecondsInput.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'

	import Button from '$lib/components/common/button/Button.svelte'
	import { Badge } from '$lib/components/common'
	import FlowPathViewer from './FlowPathViewer.svelte'
	import InputTransformSchemaForm from '$lib/components/InputTransformSchemaForm.svelte'
	import AgentResourceBar from './AgentResourceBar.svelte'
	import AiAgentStepInputs from './AiAgentStepInputs.svelte'
	import AgentToolBindings from './AgentToolBindings.svelte'
	import { getLinkedAgentTools, linkedToolsScope } from '../linkedAgentToolsStore.svelte'
	import { linkedAgentStepSchema } from '../agentResourceUtils'
	import { AI_AGENT_TOOL_AI_KEYS, AI_DECISION_TOOL_AI_KEYS } from '../agentToolUtils'
	import { setAiDecisionStep } from '../aiDecisionBranching'
	import DiffEditor from '$lib/components/DiffEditor.svelte'
	import type { ButtonProp } from '$lib/components/diffEditorTypes'
	import { loadSchemaFromModule } from '../flowInfers'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { checkIfParentLoop } from '../utils.svelte'
	import { useWorkspaceScriptSettings } from '../useWorkspaceScriptSettings.svelte'
	import ScriptSettingsBadges from '$lib/components/ScriptSettingsBadges.svelte'
	import LogViewer from '$lib/components/LogViewer.svelte'
	import DisplayResult from '$lib/components/DisplayResult.svelte'
	import ScriptFix from '$lib/components/copilot/ScriptFix.svelte'
	import { getStringError } from '$lib/components/copilot/chat/utils'
	import { getToolCallId } from '$lib/components/graph/renderers/nodes/AIToolNode.svelte'
	import { getFlowTestSession, type FlowTestTab } from '../testing/flowTestSession.svelte'
	import { StepInputValues, type StepPanelKind } from '../testing/stepInputValues.svelte'
	import StepInputValueLine from '../testing/StepInputValueLine.svelte'
	import StepResultPanel, { newestStepResult } from '../testing/StepResultPanel.svelte'
	import StepTestButton from '../testing/StepTestButton.svelte'
	import { testUpToStep } from '../testing/TestFlowButton.svelte'
	import { stepName, throughStep } from '../testing/throughStep'
	import AssetsDropdownButton from '$lib/components/assets/AssetsDropdownButton.svelte'
	import { useUiIntent } from '$lib/components/copilot/chat/flow/useUiIntent'
	import { editor as meditor } from 'monaco-editor'
	import { DynamicInput } from '$lib/utils'
	import { usePreparedAssetSqlQueries } from '$lib/infer.svelte'
	import { SvelteSet } from 'svelte/reactivity'
	import { slide } from 'svelte/transition'
	import {
		DebugToolbar,
		DebugPanel,
		DebugConsole,
		getDAPClient,
		debugState,
		resetDAPClient,
		getDebugServerUrl,
		type DebugLanguage,
		isDebuggable,
		getDebugFileExtension,
		fetchContextualVariables,
		signDebugRequest,
		getDebugErrorMessage
	} from '$lib/components/debug'
	import { Bug, CodeXml, Hand, Hourglass, Server, Terminal, Workflow } from 'lucide-svelte'
	import Popover from '$lib/components/Popover.svelte'
	import { sendUserToast, truncateHash } from '$lib/utils'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()

	const {
		selectionManager,
		previewArgs,
		flowStateStore,
		flowStore,
		pathStore,
		saveDraft,
		customUi,
		executionCount,
		opWorkspace,
		agentEditorHost,
		workspaceScriptSettingsDrawer,
		modulesTestStates,
		stepsInputArgs
	} = getContext<FlowEditorContext>('FlowEditorContext')
	const session = getFlowTestSession()

	// The agent editor's save guard uses the `tools` array identity to tell "same step" from "step
	// replaced mid-save", so a module carrying no `tools` must read as one stable array — but a
	// distinct one per module value, or a wholesale edit that keeps the module id would look
	// unchanged. Keyed by the value object, which a replacement always renews.
	type AgentTools = NonNullable<Extract<FlowModule['value'], { type: 'aiagent' }>['tools']>
	const noToolsByValue = new WeakMap<object, AgentTools>()
	function noTools(value: object): AgentTools {
		let empty = noToolsByValue.get(value)
		if (!empty) {
			empty = []
			noToolsByValue.set(value, empty)
		}
		return empty
	}

	let opWs = $derived(opWorkspace?.() ?? $operatingWorkspace)

	interface Props {
		flowModule: FlowModule
		failureModule?: boolean
		preprocessorModule?: boolean
		parentModule?: FlowModule | undefined
		previousModule: FlowModule | undefined
		scriptKind?: 'script' | 'trigger' | 'approval' | 'preprocessor'
		scriptTemplate?: 'pgsql' | 'mysql' | 'script' | 'docker' | 'powershell'
		noEditor: boolean
		enableAi: boolean
		savedModule?: FlowModule | undefined
		/** Read by nothing, like `highlightArg`: declared so that the callers passing them type-check. */
		forceTestTab?: boolean
		highlightArg?: string
		isAgentTool?: boolean
		/** Offer only values that stand on their own: no connect button, no expression option, no
		 *  prop picker column. For a tool of a saved agent, whose inputs are stored on the resource
		 *  and so cannot name any one flow's `flow_input` or `results`. A flow binds those on the
		 *  step instead, through `tool_inputs`. */
		staticOnly?: boolean
		/** Lets the agent's Tools section add a tool through the graph's own insert path. */
		flowModuleSchemaMap?: import('../map/FlowModuleSchemaMap.svelte').default
		toolDescription?: string | undefined
		/** The tool's `requires_approval` setting; only an agent tool has one. */
		toolRequiresApproval?: boolean
		/** The tool's `background` setting; only an agent tool has one. */
		toolBackground?: boolean
		/** The tool's `background_after_secs` setting; only an agent tool has one. */
		toolBackgroundAfterSecs?: number
		siblingToolNames?: string[]
	}

	let {
		flowModule = $bindable(),
		failureModule = false,
		preprocessorModule = false,
		parentModule = $bindable(),
		previousModule,
		scriptKind = 'script',
		scriptTemplate = 'script',
		noEditor,
		enableAi,
		savedModule = undefined,
		isAgentTool = false,
		staticOnly = false,
		flowModuleSchemaMap = undefined,
		toolDescription = $bindable(undefined),
		toolRequiresApproval = $bindable(),
		toolBackground = $bindable(),
		toolBackgroundAfterSecs = $bindable(),
		siblingToolNames = undefined
	}: Props = $props()

	// Withheld where the toolbar's own AI button is.
	const codeSource = $derived.by((): CodeSource | undefined => {
		if (customUi?.editorBar?.aiGen == false) return undefined
		const agent = agentEditorHost?.()
		return agent !== undefined
			? { kind: 'agent', path: agent, part: flowModule.id }
			: { kind: 'flow', path: $pathStore, part: flowModule.id }
	})

	const DEFAULT_BACKGROUND_AFTER_SECS = 30
	type BackgroundMode = 'never' | 'after' | 'always'
	let backgroundMode: BackgroundMode = $derived(
		toolBackground ? 'always' : toolBackgroundAfterSecs != undefined ? 'after' : 'never'
	)
	function setBackgroundMode(mode: BackgroundMode) {
		toolBackground = mode === 'always'
		toolBackgroundAfterSecs = mode === 'after' ? DEFAULT_BACKGROUND_AFTER_SECS : undefined
	}

	setAiDecisionStep({
		get id() {
			return flowModule.value.type === 'aidecision' && !isAgentTool ? flowModule.id : undefined
		}
	})

	// Key for the linked-agent tools store. Ancestry-qualified for a nested agent tool, whose id
	// comes from a resource and is not flow-global — it could otherwise alias a top-level step and
	// read, then overwrite, that step's tools. Flow modules keep their bare id, which is what the
	// graph looks them up by.
	let linkedToolsModuleId = $derived(
		parentModule?.value?.type === 'aiagent' ? `${parentModule.id}/${flowModule.id}` : flowModule.id
	)

	// Which step's open agent fields to remember, and which the test form reads back.
	let agentFieldsKey = $derived(`${$pathStore}:${linkedToolsModuleId}`)

	let workspaceScriptTag: string | undefined = $state(undefined)
	let workspaceScriptLang: ScriptLang | undefined = $state(undefined)
	let diffMode = $state(false)
	const diffButtons: ButtonProp[] = [
		{
			text: 'Quit diff mode',
			color: 'red',
			onClick: () => {
				hideDiffMode()
			}
		}
	]

	let editor: any | undefined = $state()
	let diffEditor: DiffEditor | undefined = $state()
	let websocketAlive = $state({
		pyright: false,
		deno: false,
		go: false,
		ruff: false,
		shellcheck: false
	})

	// `scriptKind` only records how a step was created this session, so it is back to 'script' on
	// any remount. Being a preprocessor is a property of the slot, and the editor bar's reset code
	// and script library depend on it, so derive it rather than reading the stale state.
	let editorScriptKind = $derived(preprocessorModule ? 'preprocessor' : scriptKind)

	const hubPicks = useHubPicks()
	const hubPath = $derived(
		flowModule.value.type === 'script' && flowModule.value.path?.startsWith('hub/')
			? flowModule.value.path
			: undefined
	)
	const hubDescription = $derived(
		hubPath && customUi?.hub !== false ? hubStepDescription(hubPath, $hubPicks) : undefined
	)
	const canViewHubCode = $derived(
		hubPath && !noEditor && customUi?.hubCode !== false && $roleCaps.code
	)
	let canShowChatTab = $derived(
		!preprocessorModule &&
			Boolean(flowStore.val.value?.chat_input_enabled) &&
			flowModule.value.type === 'aiagent'
	)
	let runSettings: FlowRunSettings | undefined = $state()
	let agentLinked = $derived(flowModule.value.type === 'aiagent' && Boolean(flowModule.value.agent))
	const hideHubCode = $derived(!!hubPath && !canViewHubCode)
	const linkedStep = $derived.by(() => {
		if (!session || noEditor || isAgentTool) return
		const step = flowModule.value
		if (step.type === 'flow' || (step.type === 'script' && !hideHubCode)) return step
	})
	// A tool row drills in by selecting that tool's graph node, and the graph draws tool nodes only
	// for a step's own agent (`computeAIToolNodes`). An agent used as a tool has none, so its rows
	// would offer a click that lands nowhere.
	let onSelectToolInGraph = $derived(
		isAgentTool
			? undefined
			: (toolId: string) => selectionManager.selectId(toolId, { openPanel: true })
	)
	let validCode = $state(true)
	// Undefined until the panel is measured.
	let measuredWidth = $state<number | undefined>(undefined)
	let width = $derived(measuredWidth ?? 1200)

	let assets = $derived((flowModule.value.type === 'rawscript' && flowModule.value.assets) || [])
	const flowGraphAssetsCtx = getContext<FlowGraphAssetContext | undefined>('FlowGraphAssetContext')

	// For workspace-script steps, load the referenced script's advanced settings so
	// the delegating settings tabs (concurrency, cache, ...) can show current values
	// and offer an "Edit script settings" shortcut instead of a bare warning.
	const referencedScriptSettings = useWorkspaceScriptSettings(
		() => (flowModule.value.type === 'script' ? flowModule.value.path : undefined),
		() => (flowModule.value.type === 'script' ? flowModule.value.hash : undefined),
		() => opWs
	)
	// Not for hub scripts, hash-pinned steps, embeddings that disable script editing, or roles
	// without code (why: FlowCardHeader's edit item). The drawer must also be mounted: local-dev
	// editors (Dev.svelte / flows/dev) provide the context store but never render the drawer.
	let canEditWorkspaceScriptSettings = $derived(
		flowModule.value.type === 'script' &&
			!flowModule.value.path?.startsWith('hub/') &&
			flowModule.value.hash == undefined &&
			customUi?.scriptEdit != false &&
			$roleCaps.code &&
			$workspaceScriptSettingsDrawer != undefined
	)
	// Same rule as the graph node's Run button (FlowModuleSchemaItem).
	let builderCannotTestStep = $derived(
		(flowModule.value.type === 'script' || flowModule.value.type === 'rawscript') &&
			!($roleCaps.code && $roleCaps.run)
	)

	let stepKind: StepPanelKind = $derived(isAgentTool ? 'tool' : failureModule ? 'failure' : 'step')

	// A run holds a state per call of a tool, not per tool: its panel reads the last call.
	let lastToolCall = $derived.by(() => {
		if (!session || !isAgentTool || !parentModule) return undefined
		const actions = session.moduleStates[parentModule.id]?.agent_actions ?? []
		for (let index = actions.length - 1; index >= 0; index--) {
			const action = actions[index]
			if (action.type === 'tool_call' && action.module_id === flowModule.id) {
				return { id: getToolCallId(index, parentModule.id, flowModule.id), jobId: action.job_id }
			}
		}
		return undefined
	})
	// The open step in the run on screen.
	let ran = $derived(
		!session
			? undefined
			: isAgentTool
				? lastToolCall && session.moduleStates[lastToolCall.id]
				: session.moduleStates[flowModule.id]
	)
	const stepTest = $derived(modulesTestStates.states[flowModule.id])
	let resultMark = $derived(newestStepResult(stepTest, ran))

	// With room for it, the result stays beside the inputs instead of being a tab. Never on the
	// width assumed before the panel is measured, which would mount that pane in a narrow panel.
	// Not for a preprocessor its user cannot test, which has nothing to put beside it.
	let wide = $derived(
		measuredWidth != undefined &&
			measuredWidth >= 960 &&
			!(preprocessorModule && builderCannotTestStep)
	)

	type PanelTab = 'inputs' | 'test_input' | 'result' | 'chat' | 'tool_settings' | 'advanced'
	let settingsTab = $derived<PanelTab | undefined>(
		isAgentTool ? 'tool_settings' : preprocessorModule ? undefined : 'advanced'
	)
	let tabs = $derived.by(() => {
		const list: PanelTab[] = []
		// A preprocessor has no expressions to wire: its first tab holds what a test of it sends.
		if (!preprocessorModule) list.push('inputs')
		else if (!builderCannotTestStep) list.push('test_input')
		if (!wide) list.push('result')
		if (canShowChatTab) list.push('chat')
		if (settingsTab) list.push(settingsTab)
		return list
	})

	// The tab outside a flow editor, where no session remembers it.
	let localTab = $state<FlowTestTab>('inputs')
	// Chat belongs to this step alone, so it is not a tab to remember for the next one.
	let chatOpen = $state(false)
	let choseTab = $state(false)

	// Nothing is written when the remembered tab is one this panel lacks: it shows its first tab
	// and the next panel still gets what was remembered.
	let visibleSelected = $derived.by((): PanelTab => {
		let remembered = session?.tab ?? localTab
		if (!choseTab) {
			if (opensOnResult && resultMark) remembered = 'result'
			// A new linked step has nothing to show on the previous step's Result tab.
			else if (linkedStep && !savedModule && !resultMark && remembered === 'result') {
				remembered = 'inputs'
			}
		}
		const settingsHere = !session || session.settingsFor === flowModule.id
		const wanted: PanelTab | undefined = chatOpen
			? 'chat'
			: remembered === 'result'
				? 'result'
				: remembered === 'settings' && settingsHere
					? settingsTab
					: undefined
		return wanted && tabs.includes(wanted) ? wanted : tabs[0]
	})

	function selectTab(tab: PanelTab) {
		choseTab = true
		chatOpen = tab === 'chat'
		if (chatOpen) return
		const remembered: FlowTestTab =
			tab === 'result' ? 'result' : tab === settingsTab ? 'settings' : 'inputs'
		if (session) {
			session.tab = remembered
			if (remembered === 'settings') session.settingsFor = flowModule.id
		} else {
			localTab = remembered
		}
	}

	const RESULT_DOT_CLASS = {
		success: 'bg-green-400',
		failure: 'bg-red-400',
		canceled: 'bg-gray-400',
		running: 'bg-yellow-400',
		waiting: 'bg-yellow-400'
	}
	let resultDotTitle = $derived.by(() => {
		if (!resultMark) return 'No result yet'
		return `${resultMark.from === 'test' ? 'Tested alone' : 'In this run'}: ${resultMark.status}`
	})

	let workspaceScriptNoEditReason = $derived(
		flowModule.value.type !== 'script' || canEditWorkspaceScriptSettings
			? undefined
			: flowModule.value.path?.startsWith('hub/')
				? 'Hub scripts cannot be edited from here.'
				: flowModule.value.hash != undefined
					? 'Steps pinned to a specific version cannot be edited from here.'
					: !$roleCaps.code
						? 'Your role cannot edit scripts.'
						: 'Editing script settings is not available in this editor.'
	)
	// Non-positive concurrent_limit / cache_ttl are treated as unset by the runtime (legacy rows).
	let referencedConcurrentLimit = $derived(
		referencedScriptSettings.settings?.concurrent_limit != undefined &&
			referencedScriptSettings.settings.concurrent_limit > 0
			? referencedScriptSettings.settings.concurrent_limit
			: undefined
	)
	let referencedCacheTtl = $derived(
		referencedScriptSettings.settings?.cache_ttl != undefined &&
			referencedScriptSettings.settings.cache_ttl > 0
			? referencedScriptSettings.settings.cache_ttl
			: undefined
	)
	function openWorkspaceScriptSettings() {
		if (flowModule.value.type !== 'script') return
		$workspaceScriptSettingsDrawer?.openDrawer(
			flowModule.value.path,
			flowModule.value.hash,
			async () => {
				await referencedScriptSettings.reload()
				forceReload++
			}
		)
	}

	// UI Intent handling for AI tool control
	useUiIntent(`flow-${flowModule.id}`, {
		openTab: (tab) => {
			selectAdvanced(tab)
		}
	})

	function onModulesChange(savedModule: FlowModule | undefined, flowModule: FlowModule) {
		// console.log('onModulesChange', savedModule, flowModule)
		return savedModule?.value?.type === 'rawscript' &&
			flowModule.value.type === 'rawscript' &&
			savedModule.value.content !== flowModule.value.content
			? savedModule.value.content
			: undefined
	}

	let inputTransformSchemaForm: { setArgs: (nargs: Record<string, any>) => void } | undefined =
		$state(undefined)
	// The linked agent's memory, which decides which history inputs the step offers.
	let linkedAgentConfig: { memory: unknown; provider?: unknown } | undefined = $state(undefined)

	let reloadError: string | undefined = $state(undefined)
	async function reload(flowModule: FlowModule) {
		reloadError = undefined
		try {
			const { input_transforms, schema } = await loadSchemaFromModule(flowModule, opWs)
			validCode = true

			if (inputTransformSchemaForm) {
				inputTransformSchemaForm.setArgs(input_transforms)
			} else {
				if (
					flowModule.value.type == 'rawscript' ||
					flowModule.value.type == 'script' ||
					flowModule.value.type == 'flow' ||
					flowModule.value.type == 'aiagent' ||
					flowModule.value.type == 'aidecision'
				) {
					if (!deepEqual(flowModule.value.input_transforms, input_transforms)) {
						flowModule.value.input_transforms = input_transforms
					}
				}
			}

			if (flowModule.value.type === 'rawscript' && flowModule.value.lock != undefined) {
				flowModule.value.lock = undefined
			}
			await tick()
			if (!deepEqual(schema, flowStateStore.val[flowModule.id]?.schema)) {
				if (!flowStateStore.val[flowModule.id]) {
					flowStateStore.val[flowModule.id] = { schema }
				} else {
					flowStateStore.val[flowModule.id].schema = schema
				}
			}
		} catch (e) {
			validCode = false
			reloadError = e?.message
		}
	}

	function selectAdvanced(subtab: string) {
		selectTab('advanced')
		tick().then(() => runSettings?.openSetting(subtab))
	}

	// Testing unchanged code must leave its dependency lock alone. A pending edit
	// still needs its inferred inputs before we can evaluate arguments for the test.
	let pendingInputs: Promise<void> | undefined
	async function onInlineChange(event: CustomEvent<string>) {
		if (flowModule.value.type !== 'rawscript' || flowModule.value.content === event.detail) return
		flowModule.value.content = event.detail
		pendingInputs = reload(flowModule)
		await pendingInputs
		if (debugMode && breakpointDecorations.length > 0) refreshBreakpointPositions()
	}

	async function syncCodeBeforeTest() {
		editor.flushPendingChanges()
		const inputs = pendingInputs
		await inputs
		return inputs === pendingInputs
	}

	// For the test button, which runs the test unless this returns false: a refused guard has to
	// stop it.
	async function beforeTest(active: () => boolean): Promise<boolean> {
		if (flowModule.value.type === 'rawscript') {
			const source = editor
			const ready = await source?.whenReady()
			if (!active() || source !== editor) return false
			if (!ready) {
				sendUserToast('The code editor could not load. Reopen the step to try again.', true)
				return false
			}
			if (!(await source.guardDdlBeforeRun()) || !active() || source !== editor) return false
			if (!(await syncCodeBeforeTest()) || !active()) return false
		}
		chatOpen = false
		if (!session) localTab = 'result'
		return true
	}

	// The code editor's own Cmd+Enter, which has passed the guard by the time it calls this.
	async function testFromEditor() {
		const source = editor
		const step = flowModule.id
		const selected = selectionManager.getSelectedId()
		const active = () =>
			source === editor &&
			flowModule.id === step &&
			selected === selectionManager.getSelectedId() &&
			!builderCannotTestStep &&
			$roleCaps.run
		if (!(await source?.whenReady()) || !active()) return
		if (!(await syncCodeBeforeTest()) || !active()) return
		const test = modulesTestStates.states[step]
		if (!test?.run || test.loading) return
		selectTab('result')
		await test.run(active)
	}

	function updateMock(detail: {
		enabled: boolean
		return_value?: unknown
		preview_only?: boolean
	}) {
		flowModule.mock = nextMock(flowModule.mock, detail)
		// Not a no-op: it calls the setter of a parent that binds the step through one, as an
		// agent does for its tool.
		flowModule = flowModule
		refreshStateStore(flowStore)
	}

	async function useRunInputs() {
		try {
			await session?.useRunInputs('copy')
		} catch {
			sendUserToast('Could not load the inputs for this run', true)
		}
	}

	function setOmitOutputFromConversation(omit: boolean) {
		if (flowModule.value.type !== 'aiagent') {
			return
		}

		if (omit) {
			flowModule.value.omit_output_from_conversation = true
		} else {
			delete flowModule.value.omit_output_from_conversation
		}
	}

	let forceReload = $state(0)
	let editorPanelSize = $state(
		untrack(() => noEditor) ? 0 : flowModule.value.type == 'script' ? 30 : 40
	)
	let editorSettingsPanelSize = $state(100 - untrack(() => editorPanelSize))

	function onSelectedIdChange() {
		if (!flowStateStore?.val?.[flowModule.id]?.schema && flowModule) {
			reload(flowModule)
		}
	}

	// Reached from both headers: the card header owns the script-path actions, the module
	// header the subflow ones.
	async function reloadModule() {
		if (flowModule.value.type == 'script') {
			if (flowModule.value.hash != undefined) {
				flowModule.value.hash = await getLatestHashForScript(flowModule.value.path, opWs)
			}
			forceReload++
			// Keep the surfaced concurrency/cache values and badges in sync after a
			// settings/code save from the header (path/hash may be unchanged).
			await referencedScriptSettings.reload()
			await reload(flowModule)
		}
		if (flowModule.value.type == 'flow') {
			forceReload++
			await reload(flowModule)
		}
	}

	// Dragging the splitter overrides it, until the result joins or leaves the tabs.
	let leftPanelSize = $derived(wide ? 62 : 100)
	const inputsWidth = $derived((width * leftPanelSize) / 100)

	function showDiffMode() {
		const model = editor?.getModel()
		if (model == undefined) return
		diffMode = true

		diffEditor?.showWithModelAndOriginal(
			(savedModule?.value as RawScript | undefined)?.content ?? '',
			model
		)
		editor?.hide()
	}

	function hideDiffMode() {
		diffMode = false
		diffEditor?.hide()
		editor?.show()
	}
	let lastDeployedCode = $derived(onModulesChange(savedModule, flowModule))

	let stepPropPicker = $derived(
		$executionCount != undefined && failureModule
			? getFailureStepPropPicker(flowStateStore.val, flowStore.val, previewArgs.val)
			: getStepPropPicker(
					flowStateStore.val,
					parentModule,
					previousModule,
					flowModule.id,
					flowStore.val,
					previewArgs.val,
					false
				)
	)

	$effect.pre(() => {
		flowModule.id && untrack(() => onSelectedIdChange())
	})
	let parentLoop = $derived(
		flowStore.val && flowModule ? checkIfParentLoop(flowStore.val, flowModule.id) : undefined
	)
	let stepSchema = $derived(
		agentLinked
			? linkedAgentStepSchema(flowStateStore.val[flowModule.id]?.schema ?? {})
			: (flowStateStore.val[flowModule.id]?.schema ?? {})
	)
	const hasFields = $derived(Object.keys(stepSchema.properties ?? {}).length > 0)
	const overrides = $derived(
		stepsInputArgs
			?.getManuallyEditedArgs(flowModule.id)
			.filter((key) => Object.hasOwn(stepSchema.properties ?? {}, key)) ?? []
	)
	const workerInSettings = $derived(!!session && settingsTab === 'advanced')
	const workerTag = $derived.by(() => {
		const v = flowModule.value
		if (v.type === 'script' || v.type === 'flow') return v.tag_override
		if (v.type === 'rawscript' || v.type === 'aiagent' || v.type === 'aidecision') return v.tag
	})
	function setWorkerTag(tag: string | undefined) {
		const v = flowModule.value
		if (v.type === 'script' || v.type === 'flow') v.tag_override = tag
		else if (v.type === 'rawscript' || v.type === 'aiagent' || v.type === 'aidecision') v.tag = tag
	}

	const inputValues = new StepInputValues({
		session,
		stepsInputArgs,
		mod: () => flowModule,
		kind: () => stepKind,
		ran: () => ran,
		schema: () => stepSchema,
		pickableProperties: () => stepPropPicker.pickableProperties,
		loopId: () => parentLoop?.id,
		canType: () => !builderCannotTestStep,
		workspace: () => opWs,
		stepName: (id) => stepName(flowStore.val.value, id)
	})
	// Said once above the inputs, with the run that gives those steps a result.
	const waitingNote = $derived.by(() => {
		const steps = inputValues.waitingFor
		if (!steps.length || !session || stepKind !== 'step') return
		const through = throughStep(flowStore.val.value, flowModule.id)
		if (!through) return
		const names = new Intl.ListFormat('en', { type: 'conjunction' }).format(
			steps.map((id) => stepName(flowStore.val.value, id))
		)
		return {
			text: `${names.charAt(0).toUpperCase()}${names.slice(1)} ${steps.length > 1 ? 'need' : 'needs'} to run first.`,
			title: `${through.description} Steps can change real data.`
		}
	})
	const inputChange = $derived(
		stepTest?.loading || preprocessorModule
			? undefined
			: inputValues.changedInput(stepTest?.testJob)
	)
	const pastResult = $derived(
		resultMark?.from === 'test'
			? !!inputChange ||
					(!stepTest?.loading && session?.stepChangedSinceTest(flowModule, stepTest?.testJob?.id))
			: !!resultMark && !!session?.editedSteps?.changed.has(flowModule.id)
	)
	const resultTabLabel = $derived(
		pastResult
			? isAgentTool
				? 'Past tool result'
				: 'Past step result'
			: isAgentTool
				? 'Tool result'
				: 'Step result'
	)
	// Inspect the selected run on entry. A settings shortcut still opens its own tab.
	const opensOnResult = untrack(
		() =>
			!pastResult &&
			resultMark != undefined &&
			(session?.tab !== 'settings' || session.settingsFor !== flowModule.id)
	)
	// The run holds a state for a call of a tool only once that call was opened in it.
	let inputStateText = $derived(
		isAgentTool && lastToolCall && !ran
			? 'The agent called this tool in this run. Open Tool result to read the call.'
			: inputValues.stateText
	)
	// The values under the inputs then come from two sets of flow inputs: the run's, and the
	// form's for a test of the step alone.
	let formDiffersFromRun = $derived(
		session != undefined && !session.formMatchesRun && inputValues.phase === 'ran'
	)

	let rawScriptLang = $derived(
		flowModule.value.type == 'rawscript' ? flowModule.value.language : undefined
	)

	function retrieveDynCodeAndLang(value: FlowModuleValue): DynamicInput.HelperScript | undefined {
		let helperScript: DynamicInput.HelperScript | undefined
		switch (value.type) {
			case 'script':
				helperScript = {
					source: 'deployed',
					path: value.path,
					runnable_kind: 'script'
				}
				break
			case 'rawscript':
				helperScript = {
					source: 'inline',
					code: value.content,
					lang: value.language
				}
				break
			case 'flow':
				helperScript = {
					source: 'deployed',
					path: value.path,
					runnable_kind: 'flow'
				}
				break
			default:
				helperScript = undefined
		}

		return helperScript
	}

	let preparedSqlQueries = usePreparedAssetSqlQueries(
		() => flowGraphAssetsCtx?.val.sqlQueries[flowModule.id],
		() => opWs
	)

	// Debug mode state
	let debugMode = $state(false)
	// Leave room for the step title when the history button gains its label.
	const showCodeLabel = $derived(width >= 560)
	const canFoldCode = $derived(
		!!session &&
			!noEditor &&
			flowModule.value.type === 'rawscript' &&
			!debugMode &&
			!diffMode &&
			validCode
	)
	// Choose once on entry. Editing the name or adding the first parameter must not close Monaco.
	let codeOpen = $state(
		untrack(() => {
			if (!session) return true
			if (resultMark && !pastResult) return session.showStepCode ?? false
			if (!flowModule.summary || !savedModule) return true
			return session.showStepCode ?? !hasFields
		})
	)
	// Opening a read-only preview shouldn't change the preference for inline editors.
	let previewOpen = $state(false)
	const folded = $derived(linkedStep ? !previewOpen : canFoldCode && !codeOpen)
	function toggleCode() {
		codeOpen = !codeOpen
		if (session) session.showStepCode = codeOpen
	}
	let debugBreakpoints = new SvelteSet<number>()
	let breakpointDecorations: string[] = $state([])
	let currentLineDecoration: string[] = $state([])
	let dapClient = $state<ReturnType<typeof getDAPClient> | null>(null)
	let selectedDebugFrameId: number | null = $state(null)
	let debugSessionJobId: string | null = $state(null)
	let showDebugConsole = $state(true)
	let editorPaneSize = $state(75)
	let consolePaneSize = $state(25)

	// Get the DAP server URL based on language
	const dapServerUrl = $derived(getDebugServerUrl((rawScriptLang || 'python3') as DebugLanguage))
	const debugFilePath = $derived(`/tmp/script${getDebugFileExtension(rawScriptLang ?? '')}`)
	const isDebuggableScript = $derived(isDebuggable(rawScriptLang ?? ''))
	const showDebugPanel = $derived(
		debugMode && $debugState.connected && ($debugState.running || $debugState.stopped)
	)
	const hasDebugResult = $derived(debugMode && $debugState.result !== undefined)
	const debugConsoleVisible = $derived(showDebugPanel && showDebugConsole)
	const currentDebugFrameId = $derived(selectedDebugFrameId ?? $debugState.stackFrames[0]?.id)

	// Breakpoint decoration options
	const breakpointDecorationType: meditor.IModelDecorationOptions = {
		glyphMarginClassName: 'debug-breakpoint-glyph',
		glyphMarginHoverMessage: { value: 'Breakpoint (click to remove)' },
		stickiness: 1
	}

	const currentLineDecorationType = {
		isWholeLine: true,
		className: 'debug-current-line',
		glyphMarginClassName: 'debug-current-line-glyph'
	}

	// Debug functions
	function toggleBreakpoint(line: number): void {
		if (debugBreakpoints.has(line)) {
			debugBreakpoints.delete(line)
		} else {
			debugBreakpoints.add(line)
		}
		updateBreakpointDecorations()
	}

	function updateBreakpointDecorations(): void {
		const monacoEditor = editor?.getEditor?.()
		if (!monacoEditor) return

		const decorations = Array.from(debugBreakpoints).map((line) => ({
			range: { startLineNumber: line, startColumn: 1, endLineNumber: line, endColumn: 1 },
			options: breakpointDecorationType
		}))

		const oldDecorations = untrack(() => breakpointDecorations)
		breakpointDecorations = monacoEditor.deltaDecorations(oldDecorations, decorations)
	}

	function refreshBreakpointPositions(): void {
		const monacoEditor = editor?.getEditor?.()
		if (!monacoEditor || breakpointDecorations.length === 0) return

		const model = monacoEditor.getModel()
		if (!model) return

		const newLines = new Set<number>()
		for (const decorationId of breakpointDecorations) {
			const range = model.getDecorationRange(decorationId)
			if (range) {
				newLines.add(range.startLineNumber)
			}
		}

		const oldLines = Array.from(debugBreakpoints).sort((a, b) => a - b)
		const updatedLines = Array.from(newLines).sort((a, b) => a - b)

		const positionsChanged =
			oldLines.length !== updatedLines.length ||
			oldLines.some((line, i) => line !== updatedLines[i])

		if (positionsChanged) {
			debugBreakpoints.clear()
			for (const line of newLines) {
				debugBreakpoints.add(line)
			}
			syncBreakpointsWithServer()
		}
	}

	async function syncBreakpointsWithServer(): Promise<void> {
		if (!dapClient || !dapClient.isConnected()) return
		try {
			await dapClient.setBreakpoints(debugFilePath, Array.from(debugBreakpoints))
		} catch (error) {
			console.error('Failed to sync breakpoints:', error)
		}
	}

	function updateCurrentLineDecoration(line: number | undefined): void {
		const monacoEditor = editor?.getEditor?.()
		if (!monacoEditor) return

		const oldDecorations = untrack(() => currentLineDecoration)

		if (!line) {
			currentLineDecoration = monacoEditor.deltaDecorations(oldDecorations, [])
			return
		}

		const decorations = [
			{
				range: { startLineNumber: line, startColumn: 1, endLineNumber: line, endColumn: 1 },
				options: currentLineDecorationType
			}
		]

		currentLineDecoration = monacoEditor.deltaDecorations(oldDecorations, decorations)
		monacoEditor.revealLineInCenter(line)
	}

	async function startDebugging(): Promise<void> {
		if (flowModule.value.type !== 'rawscript') return

		try {
			showDebugConsole = true
			selectedDebugFrameId = null

			resetDAPClient()
			dapClient = getDAPClient(dapServerUrl)

			const env = await fetchContextualVariables(opWs ?? '')
			const code = flowModule.value.content

			let signedPayload
			try {
				signedPayload = await signDebugRequest(opWs ?? '', code ?? '', rawScriptLang ?? 'python3')
				debugSessionJobId = signedPayload.job_id
			} catch (signError) {
				sendUserToast(getDebugErrorMessage(signError), true)
				return
			}

			// Get static args from input transforms
			const args = Object.entries(flowModule.value.input_transforms).reduce<
				Record<string, unknown>
			>((acc, [key, obj]) => {
				if (obj.type === 'static') {
					acc[key] = obj.value
				}
				return acc
			}, {})

			await dapClient.connect()
			await dapClient.initialize()
			await dapClient.setBreakpoints(debugFilePath, Array.from(debugBreakpoints))
			await dapClient.configurationDone()
			await dapClient.launch({
				code,
				cwd: '/tmp',
				args,
				callMain: true,
				env,
				token: signedPayload.token
			})
		} catch (error) {
			console.error('Failed to start debugging:', error)
			sendUserToast(getDebugErrorMessage(error), true)
		}
	}

	async function stopDebugging(): Promise<void> {
		if (!dapClient) return
		try {
			await dapClient.terminate()
			dapClient.disconnect()
		} catch (error) {
			console.error('Failed to stop debugging:', error)
		} finally {
			debugSessionJobId = null
		}
	}

	async function continueExecution(): Promise<void> {
		if (!dapClient) return
		await dapClient.continue_()
	}

	async function stepOver(): Promise<void> {
		if (!dapClient) return
		await dapClient.stepOver()
	}

	async function stepIn(): Promise<void> {
		if (!dapClient) return
		await dapClient.stepIn()
	}

	async function stepOut(): Promise<void> {
		if (!dapClient) return
		await dapClient.stepOut()
	}

	function clearAllBreakpoints(): void {
		debugBreakpoints.clear()
		updateBreakpointDecorations()
	}

	function toggleDebugMode(): void {
		if (debugMode) {
			// Exiting debug mode - clean up
			debugMode = false
			stopDebugging()
			clearAllBreakpoints()
			updateCurrentLineDecoration(undefined)
		} else {
			debugMode = true
			// The debug toolbar and its panes are where the result is.
			selectTab('result')
		}
	}

	// Subscribe to debug state changes for current line highlighting
	$effect(() => {
		const currentLine = $debugState.currentLine
		if (debugMode) {
			untrack(() => updateCurrentLineDecoration(currentLine))
		}
	})

	// Watch for language changes - exit debug mode when language changes
	let lastDebugLang: typeof rawScriptLang | undefined = undefined
	$effect(() => {
		const currentLang = rawScriptLang
		if (lastDebugLang !== undefined && lastDebugLang !== currentLang && debugMode) {
			untrack(() => {
				if (dapClient) {
					dapClient
						.terminate()
						.catch(() => {})
						.finally(() => {
							dapClient?.disconnect()
						})
				}
				resetDAPClient()
				dapClient = null
				debugMode = false
				clearAllBreakpoints()
				updateCurrentLineDecoration(undefined)
			})
		}
		lastDebugLang = currentLang
	})

	// Set up glyph margin click handler for breakpoints when debug mode is enabled
	$effect(() => {
		const monacoEditor = editor?.getEditor?.()
		if (!monacoEditor) return

		if (debugMode && isDebuggableScript) {
			monacoEditor.updateOptions({ glyphMargin: true })

			const mouseDownDisposable = monacoEditor.onMouseDown((e) => {
				if (e.target.type === 2) {
					const line = e.target.position?.lineNumber
					if (line) {
						toggleBreakpoint(line)
					}
				}
			})

			monacoEditor.addCommand(120, () => {
				const position = monacoEditor.getPosition()
				if (position) {
					toggleBreakpoint(position.lineNumber)
				}
			})

			monacoEditor.addCommand(119, () => {
				if ($debugState.stopped) continueExecution()
			})

			monacoEditor.addCommand(117, () => {
				if ($debugState.stopped) stepOver()
			})

			monacoEditor.addCommand(118, () => {
				if ($debugState.stopped) stepIn()
			})

			monacoEditor.addCommand(1143, () => {
				if ($debugState.stopped) stepOut()
			})

			return () => {
				mouseDownDisposable.dispose()
				monacoEditor.updateOptions({ glyphMargin: false })
			}
		} else {
			monacoEditor.updateOptions({ glyphMargin: false })
		}
	})

	// Clean up debug mode on destroy
	import { onDestroy as onDestroyHook } from 'svelte'
	onDestroyHook(() => {
		if (debugMode) {
			stopDebugging()
			resetDAPClient()
		}
	})
</script>

{#snippet valueLine(argName: string)}
	<StepInputValueLine values={inputValues} {argName} />
{/snippet}

{#snippet resultDot()}
	{#if !pastResult}
		<span
			class="h-2 w-2 shrink-0 rounded-full {resultMark
				? RESULT_DOT_CLASS[resultMark.status]
				: 'border border-border-normal'}"
			title={resultDotTitle}
		></span>
	{/if}
{/snippet}

{#snippet copilotFix({ jobId, result }: { jobId: string | undefined; result: unknown })}
	{@const stepError = getStringError(result)}
	{#if flowModule.value.type === 'rawscript' && editor && diffEditor && stepError}
		<ScriptFix
			lang={flowModule.value.language}
			error={stepError}
			{jobId}
			moduleId={flowModule.id}
		/>
	{/if}
{/snippet}

{#snippet workerGroup()}
	{#if customUi?.tagEdit !== false}
		<FlowModuleWorkerTagSelect
			isPreprocessor={preprocessorModule}
			placeholder={customUi?.tagSelectPlaceholder}
			noLabel={workerInSettings || customUi?.tagSelectNoLabel}
			inSettings={workerInSettings}
			nullTag={flowModule.value.type === 'flow'
				? 'subflow default'
				: (workspaceScriptTag ?? rawScriptLang ?? workspaceScriptLang)}
			tag={workerTag}
			on:change={(e) => setWorkerTag(e.detail ?? undefined)}
		/>
	{/if}
{/snippet}

{#snippet scriptBadges()}
	<ScriptSettingsBadges
		settings={referencedScriptSettings.settings}
		class={linkedStep ? '' : 'px-2 pt-2'}
		onclick={canEditWorkspaceScriptSettings ? openWorkspaceScriptSettings : undefined}
	/>
{/snippet}

{#snippet linkedPreview()}
	{#if linkedStep}
		{@const isFlow = linkedStep.type === 'flow'}
		{@const hub = linkedStep.path?.startsWith('hub/') ? linkedStep.path.split('/') : undefined}
		<div class="flex items-center gap-2">
			<div class="flex min-w-0 grow flex-wrap items-center gap-x-2 gap-y-1">
				<span class="break-all text-xs text-secondary" title={linkedStep.path}>
					{hub ? hub.slice(2).join('/') : linkedStep.path}
				</span>
				{#if reloadError || referencedScriptSettings.error}
					<Badge small color="red" title={reloadError ?? referencedScriptSettings.error}>
						Could not load {isFlow ? 'flow' : 'script'}
					</Badge>
				{/if}
				{#if linkedStep.type === 'script'}
					{#if hub}
						<Badge small>Version {hub[1]}</Badge>
					{:else if linkedStep.hash}
						<Badge small title={`Pinned version ${linkedStep.hash}`}>
							Pinned {truncateHash(linkedStep.hash)}
						</Badge>
					{:else}
						<Badge small title="Uses the latest deployed version">Latest</Badge>
					{/if}
					{@render scriptBadges()}
				{/if}
			</div>
			<Button
				unifiedSize="sm"
				variant="subtle"
				startIcon={{ icon: isFlow ? Workflow : CodeXml }}
				aria-expanded={previewOpen}
				onClick={() => (previewOpen = !previewOpen)}
			>
				{previewOpen ? 'Hide' : 'Show'}
				{isFlow ? 'flow' : 'code'}
			</Button>
		</div>
	{/if}
{/snippet}

{#if flowModule.value}
	<div class="h-full bg-surface" bind:clientWidth={measuredWidth}>
		<FlowCard
			flowModuleValue={flowModule?.value}
			linkedPreview={linkedStep ? linkedPreview : undefined}
			{noEditor}
			on:setHash={(e) => {
				if (flowModule.value.type == 'script') {
					flowModule.value.hash = e.detail
				}
			}}
			on:fork={async () => {
				const [module, state] = await fork(flowModule, opWs)
				flowModule = module
				codeOpen = true
				flowStateStore.val[module.id] = state
			}}
			on:reload={reloadModule}
			bind:summary={flowModule.summary}
			bind:description={toolDescription}
			{isAgentTool}
			{siblingToolNames}
		>
			{#snippet header()}
				{#if !workerInSettings}
					{@render workerGroup()}
				{:else if workerTag && customUi?.tagEdit !== false}
					<Button
						unifiedSize="xs"
						variant="subtle"
						title="Worker group · {workerTag}"
						startIcon={{ icon: Server }}
						onClick={() => selectAdvanced('worker-group')}
					>
						<span class="max-w-20 truncate">{workerTag}</span>
					</Button>
				{/if}
				{#if canFoldCode}
					<Button
						unifiedSize="sm"
						variant="subtle"
						startIcon={{ icon: CodeXml }}
						title={folded ? 'Show code' : 'Hide code'}
						iconOnly={!showCodeLabel}
						aria-label={folded ? 'Show code' : 'Hide code'}
						onClick={toggleCode}
					>
						{#if showCodeLabel}{folded ? 'Show code' : 'Hide code'}{/if}
					</Button>
				{/if}
				{#if !folded || linkedStep}
					<FlowModuleHeader
						module={flowModule}
						on:reload={reloadModule}
						on:createScriptFromInlineScript={async () => {
							const [module, state] = await createScriptFromInlineScript(
								flowModule,
								flowModule.id,
								flowStateStore.val[flowModule.id]?.schema,
								$pathStore,
								opWs
							)
							flowModule = module
							flowStateStore.val[module.id] = state
						}}
					/>
				{/if}
				<!-- In the header, the test stays in one place whichever tab is open and whether the
				     code is shown. Debugging starts from its own toolbar. -->
				{#if !(debugMode && isDebuggableScript)}
					<StepTestButton
						mod={flowModule}
						kind={isAgentTool ? 'tool' : 'step'}
						{beforeTest}
						compact={width < 520}
					/>
				{/if}
			{/snippet}

			<div class="h-full flex flex-col">
				{#if flowModule.value.type === 'rawscript' && !noEditor && !folded}
					<div class="px-1 border-b">
						<EditorBar
							customUi={session && !lastDeployedCode && !diffMode
								? { ...customUi?.editorBar, diffMode: false }
								: customUi?.editorBar}
							workspace={opWs}
							{validCode}
							{editor}
							lang={flowModule.value['language'] ?? 'deno'}
							{websocketAlive}
							iconOnly={width < EDITOR_BAR_WIDTH_THRESHOLD}
							compactHelpers={!!session || width < EDITOR_BAR_HELPERS_INLINE_THRESHOLD}
							kind={editorScriptKind}
							template={scriptTemplate}
							args={Object.entries(flowModule.value.input_transforms).reduce((acc, [key, obj]) => {
								acc[key] = obj.type === 'static' ? obj.value : undefined
								return acc
							}, {})}
							on:showDiffMode={showDiffMode}
							on:hideDiffMode={hideDiffMode}
							{lastDeployedCode}
							{diffMode}
						>
							{#snippet right()}
								{#if assets?.length}
									<AssetsDropdownButton {assets} />
								{/if}
								{#if isDebuggableScript && customUi?.editorBar?.debug != false && !builderCannotTestStep}
									<Button
										variant={debugMode ? 'accent' : 'subtle'}
										unifiedSize="sm"
										onclick={toggleDebugMode}
										startIcon={{ icon: Bug }}
										title="Toggle debug mode"
									>
										{debugMode ? 'Exit Debug' : 'Debug'}
									</Button>
								{/if}
								{#if showDebugPanel && !showDebugConsole}
									<Button
										variant="default"
										unifiedSize="sm"
										onclick={() => (showDebugConsole = true)}
										startIcon={{ icon: Terminal }}
										title="Show Debug Console"
									>
										Console
									</Button>
								{/if}
							{/snippet}
						</EditorBar>
					</div>
				{/if}

				{#if hubDescription}
					{#await hubDescription then description}
						{#if description}
							<div
								class="shrink-0 px-4 pb-3 text-xs leading-5 text-secondary whitespace-pre-line break-words max-h-32 overflow-auto"
							>
								{description}
							</div>
						{/if}
					{:catch}
						<!-- The step summary remains available if the Hub is offline. -->
					{/await}
				{/if}

				<div class="min-h-0 flex-grow" id="flow-editor-editor" class:folded>
					{#snippet topPaneContent()}
						{#if flowModule.value.type === 'rawscript'}
							{#if !noEditor}
								{#key flowModule.id}
									{#if debugConsoleVisible}
										<Splitpanes horizontal class="h-full">
											<Pane bind:size={editorPaneSize} minSize={20}>
												<div id="flow-editor-code-section" class="h-full relative">
													<Editor
														loadAsync
														folding
														path={$pathStore + '/' + flowModule.id}
														bind:websocketAlive
														bind:this={editor}
														class="h-full relative"
														code={flowModule.value.content}
														scriptLang={flowModule?.value?.language}
														automaticLayout={true}
														cmdEnterAction={testFromEditor}
														on:change={onInlineChange}
														formatAction={() => {
															reload(flowModule)
															saveDraft()
														}}
														fixedOverflowWidgets={true}
														args={Object.entries(flowModule.value.input_transforms).reduce(
															(acc, [key, obj]) => {
																acc[key] = obj.type === 'static' ? obj.value : undefined
																return acc
															},
															{}
														)}
														key={`flow-inline-${opWs}-${$pathStore}-${flowModule.id}`}
														{codeSource}
														preparedAssetsSqlQueries={preparedSqlQueries.current}
														customTag={flowModule.value.tag}
													/>
												</div>
											</Pane>
											<Pane bind:size={consolePaneSize} minSize={10}>
												<DebugConsole
													client={dapClient}
													currentFrameId={currentDebugFrameId}
													onClose={() => (showDebugConsole = false)}
													workspace={opWs}
													jobId={debugSessionJobId ?? undefined}
												/>
											</Pane>
										</Splitpanes>
									{:else}
										<div id="flow-editor-code-section" class="h-full relative">
											<Editor
												loadAsync
												folding
												path={$pathStore + '/' + flowModule.id}
												bind:websocketAlive
												bind:this={editor}
												class="h-full relative"
												code={flowModule.value.content}
												scriptLang={flowModule?.value?.language}
												automaticLayout={true}
												cmdEnterAction={testFromEditor}
												on:change={onInlineChange}
												formatAction={() => {
													reload(flowModule)
													saveDraft()
												}}
												fixedOverflowWidgets={true}
												args={Object.entries(flowModule.value.input_transforms).reduce(
													(acc, [key, obj]) => {
														acc[key] = obj.type === 'static' ? obj.value : undefined
														return acc
													},
													{}
												)}
												key={`flow-inline-${opWs}-${$pathStore}-${flowModule.id}`}
												{codeSource}
												preparedAssetsSqlQueries={preparedSqlQueries.current}
												customTag={flowModule.value.tag}
											/>
										</div>
									{/if}
									<DiffEditor
										open={false}
										bind:this={diffEditor}
										modifiedModel={editor?.getModel() as meditor.ITextModel}
										automaticLayout
										fixedOverflowWidgets
										defaultLang={scriptLangToEditorLang(flowModule.value.language)}
										className="h-full"
										buttons={diffMode ? diffButtons : []}
									/>
								{/key}
							{/if}
						{:else if flowModule.value.type === 'script'}
							{#if !noEditor && !hideHubCode}
								<div class="border-t">
									{#if !linkedStep}
										{@render scriptBadges()}
									{/if}
									{#key forceReload}
										<FlowModuleScript
											bind:tag={workspaceScriptTag}
											bind:language={workspaceScriptLang}
											showAllCode={previewOpen}
											path={flowModule.value.path}
											hash={flowModule.value.hash}
										/>
									{/key}
								</div>
							{/if}
						{:else if flowModule.value.type === 'flow' && !folded}
							{#key forceReload}
								<FlowPathViewer path={flowModule.value.path} />
							{/key}
						{/if}
					{/snippet}

					{#snippet resultContent()}
						{#if debugMode && isDebuggableScript}
							<div class="flex h-full flex-col">
								<div class="shrink-0" transition:slide={{ duration: 200 }}>
									<DebugToolbar
										connected={$debugState.connected}
										running={$debugState.running}
										stopped={$debugState.stopped}
										breakpointCount={debugBreakpoints.size}
										onStart={startDebugging}
										onStop={stopDebugging}
										onContinue={continueExecution}
										onStepOver={stepOver}
										onStepIn={stepIn}
										onStepOut={stepOut}
										onClearBreakpoints={clearAllBreakpoints}
										onExitDebug={toggleDebugMode}
									/>
								</div>
								<div class="min-h-0 flex-1">
									{#if showDebugPanel || hasDebugResult}
										<Splitpanes horizontal class="h-full">
											<Pane size={50} minSize={15}>
												<Splitpanes horizontal class="h-full">
													<Pane size={50} minSize={10}>
														<LogViewer
															small
															content={$debugState.logs}
															isLoading={$debugState.running && !$debugState.stopped}
															tag={undefined}
														/>
													</Pane>
													<Pane size={50} minSize={10}>
														{#if hasDebugResult}
															<div class="h-full p-2 overflow-auto">
																<DisplayResult
																	result={$debugState.result}
																	language={rawScriptLang}
																/>
															</div>
														{:else}
															<div
																class="h-full flex items-center justify-center text-sm text-tertiary"
															>
																{#if $debugState.running && !$debugState.stopped}
																	Running...
																{:else if $debugState.stopped}
																	Paused at breakpoint
																{:else}
																	Waiting for debug session
																{/if}
															</div>
														{/if}
													</Pane>
												</Splitpanes>
											</Pane>
											<Pane size={50} minSize={15}>
												<DebugPanel
													stackFrames={$debugState.stackFrames}
													scopes={$debugState.scopes}
													variables={$debugState.variables}
													client={dapClient}
													bind:selectedFrameId={selectedDebugFrameId}
												/>
											</Pane>
										</Splitpanes>
									{:else}
										<div class="h-full flex items-center justify-center text-sm text-tertiary">
											Click "Debug" in the toolbar to start debugging
										</div>
									{/if}
								</div>
							</div>
						{:else}
							<StepResultPanel
								mod={flowModule}
								{ran}
								kind={stepKind}
								loopId={parentLoop?.id}
								workspace={opWs}
								disablePin={preprocessorModule || failureModule}
								canTest={!builderCannotTestStep}
								{inputChange}
								onEditInputs={hasFields &&
								!preprocessorModule &&
								!builderCannotTestStep &&
								visibleSelected !== 'inputs'
									? () => selectTab('inputs')
									: undefined}
								callJobId={lastToolCall?.jobId}
								onUpdateMock={updateMock}
								{copilotFix}
							/>
						{/if}
					{/snippet}

					{#snippet bottomPaneContent()}
						<Splitpanes>
							<Pane minSize={36} bind:size={leftPanelSize}>
								<div class="flex flex-col relative h-[99.99%]">
									<Tabs
										selected={visibleSelected}
										on:selected={(event) => selectTab(event.detail as PanelTab)}
										wrapperClass="shrink-0"
										class={inputsWidth < 485 ? '[&>button]:px-0' : ''}
									>
										<!-- A tool's inputs are arguments of the tool, not of a step in the flow;
										     `tool_inputs` is what the rest of the codebase calls them. -->
										{#if tabs.includes('inputs')}
											<Tab value="inputs" label={isAgentTool ? 'Tool inputs' : 'Inputs'}>
												{#snippet extra()}
													{#if overrides.length && !builderCannotTestStep}
														<Badge
															small
															color="gray"
															title={`Only tests of this ${isAgentTool ? 'tool' : 'step'} use overrides for ${overrides.join(', ')}. Flow tests use the configured inputs.`}
														>
															<span
																>{overrides.length}<span class:sr-only={inputsWidth < 415}
																	>&nbsp;{overrides.length === 1 ? 'override' : 'overrides'}</span
																></span
															>
														</Badge>
													{/if}
												{/snippet}
											</Tab>
										{/if}
										{#if tabs.includes('test_input')}
											<Tab value="test_input" label="Test input" />
										{/if}
										{#if tabs.includes('result')}
											<Tab value="result" label={resultTabLabel}>
												{#snippet extra()}
													{@render resultDot()}
												{/snippet}
											</Tab>
										{/if}
										{#if canShowChatTab && flowModule.value.type === 'aiagent'}
											<Tab
												value="chat"
												active={Boolean(flowModule.value.omit_output_from_conversation)}
												label="Chat"
											/>
										{/if}
										{#if isAgentTool}
											<Tab value="tool_settings" label="Tool settings">
												{#snippet extra()}
													{#if toolRequiresApproval || backgroundMode !== 'never'}
														<div class="flex flex-row items-center gap-1 text-secondary">
															{#if toolRequiresApproval}
																<Popover notClickable>
																	<Hand size={12} />
																	{#snippet text()}Require approval · On{/snippet}
																</Popover>
															{/if}
															{#if backgroundMode !== 'never'}
																<Popover notClickable>
																	<Hourglass size={12} />
																	{#snippet text()}Run in background · {backgroundMode === 'always'
																			? 'Always'
																			: `After ${toolBackgroundAfterSecs}s`}{/snippet}
																</Popover>
															{/if}
														</div>
													{/if}
												{/snippet}
											</Tab>
										{/if}
										{#if !preprocessorModule && !isAgentTool}
											<Tab value="advanced" label="Run settings">
												{#snippet extra()}
													<StepSettingsBadges {flowModule} />
												{/snippet}
											</Tab>
										{/if}
									</Tabs>
									{#if visibleSelected === 'inputs' && (flowModule.value.type == 'rawscript' || flowModule.value.type == 'script' || flowModule.value.type == 'flow' || flowModule.value.type == 'aiagent' || flowModule.value.type == 'aidecision')}
										<div class="flex-1 overflow-auto" id="flow-editor-step-input">
											<!-- `sidePane` under `staticOnly`: that column only opens on a connect,
											     and there is no connect button to open it. -->
											<PropPickerWrapper
												pickableProperties={stepPropPicker.pickableProperties}
												error={failureModule}
												noPadding
												sidePane={staticOnly}
												dropdown={!staticOnly}
											>
												{#if reloadError}
													<div
														title={reloadError}
														class="absolute left-2 top-2 rounded-full w-2 h-2 bg-red-300"
													></div>
												{/if}
												{#if flowModule.value.type === 'aiagent'}
													<!-- Inside the wrapper so the card scrolls with the inputs (a single
													scroll region) instead of stacking a second scrollbar above it. -->
													<AgentResourceBar
														moduleId={linkedToolsModuleId}
														opWorkspace={opWs}
														flowPath={$pathStore}
														fromAgentEditor={agentEditorHost?.() != undefined}
														bind:linkedAgent={linkedAgentConfig}
														chatInputEnabled={flowStore.val.value?.chat_input_enabled ?? false}
														bind:agent={
															() =>
																flowModule.value.type === 'aiagent'
																	? flowModule.value.agent
																	: undefined,
															(v) => {
																if (flowModule.value.type === 'aiagent') {
																	flowModule.value.agent = v
																}
															}
														}
														bind:inputTransforms={
															() => (flowModule.value as any).input_transforms,
															(v) => {
																if (flowModule.value.type === 'aiagent') {
																	;(flowModule.value as any).input_transforms = v
																}
															}
														}
														bind:tools={
															() =>
																flowModule.value.type === 'aiagent'
																	? (flowModule.value.tools ?? noTools(flowModule.value))
																	: noTools(flowModule),
															(v) => {
																if (flowModule.value.type === 'aiagent') {
																	flowModule.value.tools = v
																}
															}
														}
														bind:toolInputs={
															() =>
																flowModule.value.type === 'aiagent'
																	? (flowModule.value.tool_inputs ?? {})
																	: {},
															(v) => {
																if (flowModule.value.type === 'aiagent') {
																	// An emptied map reverts to absent so the doc matches its pre-override state.
																	flowModule.value.tool_inputs =
																		Object.keys(v).length > 0 ? v : undefined
																}
															}
														}
													/>
												{/if}
												{#if hasFields && (inputStateText || formDiffersFromRun || waitingNote)}
													<div
														class="flex flex-wrap items-center gap-x-2 gap-y-1 px-2 pt-2 text-2xs text-secondary xl:px-4"
													>
														{#if inputStateText}
															<span>{inputStateText}</span>
														{/if}
														{#if waitingNote && session}
															<span>{waitingNote.text}</span>
															<Button
																variant="subtle"
																unifiedSize="xs"
																title={waitingNote.title}
																onClick={() =>
																	testUpToStep(
																		{ session, flowStore, selectionManager },
																		flowModule.id
																	)}
															>
																Test up to this step
															</Button>
														{/if}
														{#if formDiffersFromRun}
															<span>The current flow inputs differ from this run.</span>
															<Button variant="subtle" unifiedSize="xs" onClick={useRunInputs}>
																Load run inputs
															</Button>
														{/if}
													</div>
												{/if}
												{#if flowModule.value.type === 'aiagent'}
													<AiAgentStepInputs
														class="px-2 xl:px-4 pb-8"
														bind:this={inputTransformSchemaForm}
														pickableProperties={stepPropPicker.pickableProperties}
														schema={agentLinked
															? linkedAgentStepSchema(
																	flowStateStore.val[flowModule.id]?.schema ?? {}
																)
															: (flowStateStore.val[flowModule.id]?.schema ?? {})}
														previousModuleId={previousModule?.id}
														bind:args={
															() => {
																// @ts-ignore
																return flowModule?.value?.input_transforms
															},
															(v) => {
																if (
																	typeof flowModule?.value === 'object' &&
																	flowModule?.value !== null
																) {
																	// @ts-ignore
																	flowModule.value.input_transforms = v
																}
															}
														}
														extraLib={stepPropPicker.extraLib}
														{enableAi}
														{isAgentTool}
														noConnect={staticOnly}
														noJavascript={staticOnly}
														allowedAiTransforms={isAgentTool ? AI_AGENT_TOOL_AI_KEYS : undefined}
														helperScript={retrieveDynCodeAndLang(flowModule.value)}
														chatInputEnabled={flowStore.val.value?.chat_input_enabled ?? false}
														workspace={opWs}
														visibilityKey={agentFieldsKey}
														linkedAgent={agentLinked ? linkedAgentConfig : undefined}
														{agentLinked}
														tools={agentLinked
															? getLinkedAgentTools(
																	linkedToolsScope(opWs, $pathStore),
																	linkedToolsModuleId
																)
															: (flowModule.value.tools ?? [])}
														onSelectTool={onSelectToolInGraph}
														onAddTool={flowModuleSchemaMap
															? (detail) =>
																	flowModuleSchemaMap?.addToolToAgent(flowModule.id, detail)
															: undefined}
														{valueLine}
														aiFill={false}
													/>
												{:else}
													<InputTransformSchemaForm
														class="px-2 xl:px-4 pb-8"
														bind:this={inputTransformSchemaForm}
														pickableProperties={stepPropPicker.pickableProperties}
														schema={flowStateStore.val[flowModule.id]?.schema ?? {}}
														previousModuleId={previousModule?.id}
														bind:args={
															() => {
																// @ts-ignore
																return flowModule?.value?.input_transforms
															},
															(v) => {
																if (
																	typeof flowModule?.value === 'object' &&
																	flowModule?.value !== null
																) {
																	// @ts-ignore
																	flowModule.value.input_transforms = v
																}
															}
														}
														extraLib={stepPropPicker.extraLib}
														{enableAi}
														{isAgentTool}
														noConnect={staticOnly}
														noJavascript={staticOnly}
														allowedAiTransforms={isAgentTool &&
														flowModule.value.type === 'aidecision'
															? AI_DECISION_TOOL_AI_KEYS
															: undefined}
														helperScript={retrieveDynCodeAndLang(flowModule.value)}
														chatInputEnabled={flowStore.val.value?.chat_input_enabled ?? false}
														workspace={opWs}
														{valueLine}
													/>
												{/if}
												{#if agentLinked}
													<!-- Linked agent: the resource's tools with their inputs rebindable to this
													flow; overrides persist on the step as tool_inputs (diff from the resource). -->
													<AgentToolBindings
														tools={getLinkedAgentTools(
															linkedToolsScope(opWs, $pathStore),
															linkedToolsModuleId
														)}
														pickableProperties={stepPropPicker.pickableProperties}
														extraLib={stepPropPicker.extraLib}
														workspace={opWs}
														bind:toolInputs={
															() =>
																flowModule.value.type === 'aiagent'
																	? (flowModule.value.tool_inputs ?? {})
																	: {},
															(v) => {
																if (flowModule.value.type === 'aiagent') {
																	// An emptied map reverts to absent so the doc matches its pre-override state.
																	flowModule.value.tool_inputs =
																		Object.keys(v).length > 0 ? v : undefined
																}
															}
														}
													/>
												{/if}
											</PropPickerWrapper>
										</div>
									{:else if visibleSelected === 'test_input'}
										<div class="flex-1 overflow-auto p-4">
											<ModulePreviewForm
												pickableProperties={stepPropPicker.pickableProperties}
												mod={flowModule}
												schema={stepSchema}
											/>
										</div>
									{:else if visibleSelected === 'result'}
										<div class="min-h-0 flex-1">
											{@render resultContent()}
										</div>
									{:else if visibleSelected === 'chat' && canShowChatTab && flowModule.value.type === 'aiagent'}
										<div class="flex-1 overflow-auto p-4">
											<Section label="Conversation output">
												<Toggle
													size="xs"
													checked={Boolean(flowModule.value.omit_output_from_conversation)}
													on:change={(event) => {
														setOmitOutputFromConversation(event.detail)
													}}
													options={{
														right: 'Omit assistant and tool messages from the flow conversation',
														rightTooltip:
															'When enabled, this AI agent still runs normally, but its assistant response and tool-use messages are not stored in chat-mode conversation history.'
													}}
												/>
											</Section>
										</div>
									{:else if visibleSelected === 'tool_settings' && isAgentTool}
										<div class="flex flex-1 flex-col gap-6 overflow-auto p-4">
											<Section label="Approval">
												<Toggle
													size="xs"
													textClass="text-xs font-normal text-primary"
													disabled={noEditor}
													bind:checked={
														() => toolRequiresApproval ?? false, (v) => (toolRequiresApproval = v)
													}
													options={{
														right: 'Require approval',
														rightTooltip:
															'Each call waits for someone to approve or reject it from the run page or the chat, without holding a worker. Other calls in the same turn run right away. A rejected call is reported to the agent as not run. An agent used as a tool of another agent cannot wait, so it leaves such tools out.'
													}}
												/>
											</Section>
											<Section
												label="Run in background"
												tooltip="A call in the background answers the agent with its job id, and the agent keeps working. The result reaches it in a later message. If it finishes its answer first, it waits for the result without holding a worker."
											>
												<div class="flex flex-col gap-2">
													<ToggleButtonGroup
														disabled={noEditor}
														selected={backgroundMode}
														onSelected={setBackgroundMode}
													>
														{#snippet children({ item })}
															<ToggleButton
																value="never"
																label="Never"
																tooltip="The agent waits for the result."
																{item}
															/>
															<ToggleButton
																value="after"
																label="After a delay"
																tooltip="The agent waits for the result up to a delay, then the call continues in the background."
																{item}
															/>
															<ToggleButton
																value="always"
																label="Always"
																tooltip="The agent is answered as soon as the job starts."
																{item}
															/>
														{/snippet}
													</ToggleButtonGroup>
													{#if backgroundMode === 'after'}
														<SecondsInput
															disabled={noEditor}
															bind:seconds={
																() => toolBackgroundAfterSecs ?? DEFAULT_BACKGROUND_AFTER_SECS,
																(v) => (toolBackgroundAfterSecs = Math.max(1, v ?? 1))
															}
														/>
													{/if}
												</div>
											</Section>
										</div>
									{:else if visibleSelected === 'advanced'}
										<FlowRunSettings
											workerGroup={workerInSettings ? workerGroup : undefined}
											bind:this={runSettings}
											onApplyS3Snippet={(code) => {
												codeOpen = true
												editor?.setCode(code)
											}}
											bind:flowModule
											{isAgentTool}
											{parentModule}
											{previousModule}
											selectedId={flowModule.id}
											{referencedConcurrentLimit}
											referencedConcurrencyTimeWindowS={referencedScriptSettings.settings
												?.concurrency_time_window_s}
											workspaceScriptCacheTtl={referencedCacheTtl}
											loadingWorkspaceScript={referencedScriptSettings.loading}
											workspaceScriptError={referencedScriptSettings.error}
											canEditWorkspaceScript={canEditWorkspaceScriptSettings}
											{workspaceScriptNoEditReason}
											onEditWorkspaceScript={openWorkspaceScriptSettings}
										/>
									{/if}
								</div>
							</Pane>
							{#if wide}
								<Pane minSize={20} class="relative">
									<div class="flex h-full flex-col">
										<!-- Shaped as a tab, so that it lines up with the strip beside it. -->
										<div class="flex shrink-0 border-b">
											<div
												class="border-b-2 border-transparent px-2 py-1 text-xs font-semibold text-emphasis"
											>
												<div class="my-1 flex items-center gap-2 px-2">
													{resultTabLabel}
													{@render resultDot()}
												</div>
											</div>
										</div>
										<div class="min-h-0 flex-1">
											{@render resultContent()}
										</div>
									</div>
								</Pane>
							{/if}
						</Splitpanes>
					{/snippet}

					{#if flowModule.value.type === 'aiagent' || flowModule.value.type === 'aidecision' || hideHubCode || (noEditor && flowModule.value.type !== 'flow')}
						<!-- Top pane has no content to show (aiagent has no editor; rawscript/script
						gate their content on !noEditor). Skip the Splitpanes wrapper entirely so
						there's no orphan splitter. type === 'flow' still renders FlowPathViewer
						even with noEditor, so it falls into the Splitpanes branch below. -->
						<div class="h-full">
							{@render bottomPaneContent()}
						</div>
					{:else}
						<Splitpanes horizontal>
							<Pane bind:size={editorPanelSize} minSize={10} class="relative step-code">
								{@render topPaneContent()}
							</Pane>
							<Pane bind:size={editorSettingsPanelSize} minSize={20} class="step-fields">
								{@render bottomPaneContent()}
							</Pane>
						</Splitpanes>
					{/if}
				</div>
			</div>
		</FlowCard>
	</div>
{:else}
	Incorrect flow module type
{/if}

<style>
	/* Keep the editor model alive when folded for pending writes, diffing and undo. */
	.folded > :global(.splitpanes > .step-code),
	.folded > :global(.splitpanes > .splitpanes__splitter) {
		display: none;
	}
	.folded > :global(.splitpanes > .step-fields) {
		height: 100% !important;
	}
</style>
