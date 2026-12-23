import { DEFAULT_AGENT_MEMORY } from './agentFormFields'
import { draftableScriptPath, ownScriptDraft } from './linkedDrafts.svelte'
import type { Schema } from '$lib/common'
import {
	ScriptService,
	type FlowModule,
	type PathFlow,
	type PathScript,
	type RawScript,
	type OpenFlow,
	type Script
} from '$lib/gen'
import { initialCode } from '$lib/script_helpers'
import { inferAssets } from '$lib/infer'
import { userStore, workspaceStore } from '$lib/stores'
import { getScriptByPath } from '$lib/scripts'
import { get } from 'svelte/store'
import type { FlowModuleState, FlowState } from './flowState'
import { emptyFlowModuleState } from './utils.svelte'
import { NEVER_TESTED_THIS_FAR } from './models'
import { loadSchemaFromModule } from './flowInfers'
import { nextId } from './flowModuleNextId'
import { findNextAvailablePath } from '$lib/path'
import type { FlowEditorContext } from './types'
import { push } from '$lib/history.svelte'
import { emptySchema, type StateStore } from '$lib/utils'
import { newAgentProvider } from '../copilot/workspaceModels'
import { loadWorkspaceCopilotInfo } from '$lib/aiStore'
import { stepSettingDefaults } from './flowStepSettings'
import type { InlineScript, InsertKind } from '$lib/components/graph/graphBuilder.svelte'
import {
	agentToolToFlowModule,
	createAiAgentTool,
	createAiDecisionTool,
	createMcpTool,
	createWebsearchTool,
	createQuestionTool,
	newAiDecisionInputTransforms,
	newFlowModuleAgentTool,
	SPECIAL_TOOL_KINDS,
	type AgentTool,
	type SpecialToolKind
} from './agentToolUtils'

export async function loadFlowModuleState(
	flowModule: FlowModule,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string,
	/** Scripts a test of this flow runs from the user's draft (`draftedScriptPaths`). */
	drafted?: Set<string>
): Promise<FlowModuleState> {
	try {
		const draftPath = draftableScriptPath(flowModule)
		const fromDraft = !!draftPath && !!drafted?.has(draftPath)
		const { input_transforms, schema } = await loadSchemaFromModule(
			flowModule,
			workspace,
			fromDraft
		)

		// A step on a draft shows the draft's inputs but keeps its own: opening the flow must not
		// change it, and an input the draft drops still holds its value for the deployed script.
		if (
			!fromDraft &&
			(flowModule.value.type == 'script' ||
				flowModule.value.type == 'rawscript' ||
				flowModule.value.type == 'flow' ||
				flowModule.value.type == 'aiagent' ||
				flowModule.value.type == 'aidecision')
		) {
			flowModule.value.input_transforms = input_transforms
		}

		return {
			schema,
			schemaFromDraft: fromDraft || undefined,
			previewResult: NEVER_TESTED_THIS_FAR
		}
	} catch (e) {
		console.debug(e)
		// Leave schema undefined so onSelectedIdChange in FlowModuleComponent
		// can detect the failed inference and retry when the module is selected.
		return {
			previewResult: NEVER_TESTED_THIS_FAR
		}
	}
}

export async function pickScript(
	path: string,
	summary: string,
	id: string,
	hash?: string,
	kind?: string,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string
): Promise<[FlowModule & { value: PathScript }, FlowModuleState]> {
	const flowModule: FlowModule & { value: PathScript } = {
		id,
		value: { type: 'script', path, hash, input_transforms: {}, is_trigger: kind === 'trigger' },
		summary
	}

	return [flowModule, await loadFlowModuleState(flowModule, workspace)]
}

export async function pickFlow(
	path: string,
	summary: string,
	id: string,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string
): Promise<[FlowModule & { value: PathFlow }, FlowModuleState]> {
	const flowModule: FlowModule & { value: PathFlow } = {
		id,
		value: { type: 'flow', path, input_transforms: {} },
		summary
	}

	return [flowModule, await loadFlowModuleState(flowModule, workspace)]
}

export async function createInlineScriptModule(
	language: RawScript['language'],
	kind: Script['kind'],
	subkind: 'pgsql' | 'flow' | 'claudesandbox' | 'pisandbox' | undefined,
	id: string,
	summary?: string
): Promise<[FlowModule, FlowModuleState]> {
	const code = initialCode(language, kind, subkind)

	// Needed when the predefined code has assets in it
	const inferResult = await inferAssets(language, code)
	const assets =
		inferResult.status === 'ok' && inferResult.assets.length > 0 ? inferResult.assets : undefined

	const flowModule: FlowModule = {
		id,
		summary,
		value: {
			type: 'rawscript',
			content: code,
			language,
			input_transforms: {},
			...(kind === 'trigger' ? { is_trigger: true } : {}),
			...(assets ? { assets } : {})
		}
	}

	return [flowModule, await loadFlowModuleState(flowModule)]
}

export async function createLoop(
	id: string,
	enabledAi: boolean
): Promise<[FlowModule, FlowModuleState]> {
	const loopFlowModule: FlowModule = {
		id,
		value: {
			type: 'forloopflow',
			modules: [],
			iterator: { type: 'javascript', expr: enabledAi ? '' : "['dynamic or static array']" },
			skip_failures: true
		}
	}

	const flowModuleState = await loadFlowModuleState(loopFlowModule)
	return [loopFlowModule, flowModuleState]
}

export async function createWhileLoop(id: string): Promise<[FlowModule, FlowModuleState]> {
	const loopFlowModule: FlowModule = {
		id,
		value: {
			type: 'whileloopflow',
			modules: [],
			skip_failures: false
		}
	}

	const flowModuleState = await loadFlowModuleState(loopFlowModule)
	return [loopFlowModule, flowModuleState]
}

export async function createBranches(id: string): Promise<[FlowModule, FlowModuleState]> {
	const branchesFlowModules: FlowModule = {
		id,
		value: {
			type: 'branchone',
			branches: [],
			default: []
		},
		summary: ''
	}

	const flowModuleState = await loadFlowModuleState(branchesFlowModules)

	return [branchesFlowModules, flowModuleState]
}

export async function createBranchAll(id: string): Promise<[FlowModule, FlowModuleState]> {
	const branchesFlowModules: FlowModule = {
		id,
		value: {
			type: 'branchall',
			branches: [{ modules: [] }],
			parallel: true
		},
		summary: ''
	}

	const flowModuleState = await loadFlowModuleState(branchesFlowModules)

	return [branchesFlowModules, flowModuleState]
}

/** The provider a new agent starts on in `workspace`, from its AI settings when they load. */
async function newWorkspaceAgentProvider(workspace: string | undefined) {
	const ws = workspace ?? get(workspaceStore)
	const info = ws ? await loadWorkspaceCopilotInfo(ws).catch(() => undefined) : undefined
	return newAgentProvider(info)
}

export async function createAiAgent(
	id: string,
	agentPath?: string,
	chatInputEnabled = false,
	workspace?: string
): Promise<[FlowModule, FlowModuleState]> {
	const providerValue = agentPath ? undefined : await newWorkspaceAgentProvider(workspace)

	// A step linked to a saved agent reads its brain and tools from the resource, so it carries only
	// the flow-local inputs: seeding `provider` would leave a transform it never reads.
	const aiAgentFlowModules: FlowModule = {
		id,
		value: {
			type: 'aiagent',
			...(agentPath ? { agent: agentPath } : {}),
			tools: [],
			input_transforms: {
				...(!providerValue
					? {}
					: {
							provider: { type: 'static', value: providerValue },
							// A chat agent answers a conversation, so it remembers it from the start.
							...(chatInputEnabled
								? {
										memory: {
											type: 'static' as const,
											value: structuredClone(DEFAULT_AGENT_MEMORY)
										}
									}
								: {})
						}),
				user_message: { type: 'static', value: undefined }
			}
		}
	}

	const flowModuleState = await loadFlowModuleState(aiAgentFlowModules)

	return [aiAgentFlowModules, flowModuleState]
}

export async function createAiDecision(id: string): Promise<[FlowModule, FlowModuleState]> {
	const decisionModule: FlowModule = {
		id,
		summary: '',
		value: { type: 'aidecision', input_transforms: newAiDecisionInputTransforms() }
	}

	const flowModuleState = await loadFlowModuleState(decisionModule)

	return [decisionModule, flowModuleState]
}

export async function createFlow(id: string): Promise<[FlowModule, FlowModuleState]> {
	const flowFlowModules: FlowModule = {
		id,
		value: {
			type: 'flow',
			path: '',
			input_transforms: {}
		},
		summary: ''
	}

	const flowModuleState = await loadFlowModuleState(flowFlowModules)

	return [flowFlowModules, flowModuleState]
}

export async function fork(
	flowModule: FlowModule,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string
): Promise<[FlowModule & { value: RawScript }, FlowModuleState]> {
	if (flowModule.value.type !== 'script') {
		throw new Error('Can only fork a script module')
	}
	const { path, hash, input_transforms, is_trigger, tag_override } = flowModule.value
	const ws = workspace ?? get(workspaceStore)!
	// The code the step shows and its test runs use: the user's draft, when there is one.
	const draftPath = draftableScriptPath(flowModule)
	const draft = draftPath ? await ownScriptDraft(draftPath, ws) : undefined
	const { content, language } =
		draft ??
		(hash && !path.startsWith('hub/')
			? await ScriptService.getScriptByHash({ workspace: ws, hash })
			: await getScriptByPath(path, workspace))
	const forked: FlowModule & { value: RawScript } = {
		...flowModule,
		value: {
			type: 'rawscript',
			language: language as RawScript['language'],
			content,
			path,
			input_transforms,
			is_trigger,
			tag: tag_override
		}
	}
	return [forked, await loadFlowModuleState(forked, workspace)]
}

export function emptyModule(flowState: FlowState, fullFlow: OpenFlow, flow?: boolean): FlowModule {
	return {
		id: nextId(flowState, fullFlow),
		value: { type: 'identity', flow }
	}
}

export async function createScriptFromInlineScript(
	flowModule: FlowModule,
	suffix: string,
	schema: Schema | undefined,
	flowPath: string,
	// The session's acting workspace when the flow editor runs in an AI session;
	// falls back to the navigation workspace outside a session.
	workspace?: string
): Promise<[FlowModule & { value: PathScript }, FlowModuleState]> {
	const user = get(userStore)

	if (flowModule.value.type != 'rawscript') {
		throw new Error("Can't create script from non-inline script")
	}

	const originalScriptPath = flowModule.value.path
	const wasForked = Boolean(originalScriptPath)

	if (wasForked && originalScriptPath) {
		const [_first, _second, ...others] = originalScriptPath.split('/')
		suffix = others.join('/')
	}

	const path = `${flowPath}/${suffix}`
	const forkedDescription = wasForked ? `as a fork of ${originalScriptPath}` : ''
	const description = `This script was edited in place of flow ${flowPath} ${forkedDescription} by ${user?.username}.`

	const availablePath = await findNextAvailablePath(path, workspace)

	await ScriptService.createScript({
		workspace: workspace ?? get(workspaceStore)!,
		requestBody: {
			path: availablePath,
			summary: flowModule.summary ?? '',
			description,
			content: flowModule.value.content,
			parent_hash: undefined,
			schema,
			is_template: false,
			language: flowModule.value.language,
			kind: flowModule.value.is_trigger ? 'trigger' : 'script'
		}
	})

	// Not pinned to the new version's hash: the hash covers the version history and the deployer,
	// so the same script deployed to another workspace gets another hash, and a flow carrying the
	// pin there (git sync, `wmill sync push`) fails with "script not found".
	const { input_transforms, is_trigger, tag } = flowModule.value
	const saved: FlowModule & { value: PathScript } = {
		...flowModule,
		value: { type: 'script', path: availablePath, input_transforms, is_trigger, tag_override: tag }
	}
	return [saved, await loadFlowModuleState(saved, workspace)]
}

export function deleteFlowStateById(id: string, flowStateStore: StateStore<FlowState>) {
	delete flowStateStore.val[id]
}

export function sliceModules(
	modules: FlowModule[],
	upTo: number,
	idOrders: string[]
): FlowModule[] {
	return modules
		.filter((x) => idOrders.indexOf(x.id) <= upTo)
		.map((m) => {
			if (idOrders.indexOf(m.id) == upTo) {
				return m
			}
			if (m.value.type === 'forloopflow') {
				m.value.modules = sliceModules(m.value.modules, upTo, idOrders)
			} else if (m.value.type === 'branchone') {
				m.value.branches = m.value.branches.map((b) => {
					b.modules = sliceModules(b.modules, upTo, idOrders)
					return b
				})
				m.value.default = sliceModules(m.value.default, upTo, idOrders)
			} else if (m.value.type === 'branchall') {
				m.value.branches = m.value.branches.map((b) => {
					b.modules = sliceModules(b.modules, upTo, idOrders)
					return b
				})
			}
			return m
		})
}

type InsertContext = Pick<
	FlowEditorContext,
	'flowStore' | 'flowStateStore' | 'history' | 'pathStore' | 'getStoragePath' | 'opWorkspace'
>

// Normal edits replace the flow snapshot. Navigation can reuse the store for another draft,
// and reloading even the same draft replaces the state map that reserves pending step IDs.
export function captureFlowTarget(editor: InsertContext) {
	const currentPath = editor.getStoragePath ?? (() => get(editor.pathStore))
	const currentWorkspace = () => editor.opWorkspace?.() ?? get(workspaceStore)
	const path = currentPath()
	const workspace = currentWorkspace()
	const states = editor.flowStateStore.val
	return () =>
		path !== undefined &&
		currentPath() === path &&
		currentWorkspace() === workspace &&
		editor.flowStateStore.val === states
}

export async function insertNewPreprocessorModule(
	editor: InsertContext,
	inlineScript?: {
		language: RawScript['language']
	},
	wsScript?: { path: string; summary: string; hash: string | undefined },
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string
) {
	const isCurrent = captureFlowTarget(editor)
	let module: FlowModule = {
		id: 'preprocessor',
		value: { type: 'identity' }
	}
	let state = emptyFlowModuleState()

	if (inlineScript) {
		;[module, state] = await createInlineScriptModule(
			inlineScript.language,
			'preprocessor',
			undefined,
			'preprocessor'
		)
	} else if (wsScript) {
		;[module, state] = await pickScript(
			wsScript.path,
			wsScript.summary,
			module.id,
			wsScript.hash,
			undefined,
			workspace
		)
	}

	// A captured event can fill the same slot while the picker loads the script.
	if (!isCurrent() || editor.flowStore.val.value.preprocessor_module) return false
	editor.flowStore.val.value.preprocessor_module = module
	editor.flowStateStore.val[module.id] = state
	return true
}

export async function insertNewFailureModule(
	editor: InsertContext,
	inlineScript?: {
		language: RawScript['language']
		subkind: 'pgsql' | 'flow'
		instructions?: string
	},
	wsScript?: { path: string; summary: string; hash: string | undefined },
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string
) {
	const { flowStore, flowStateStore, history } = editor
	if (flowStore.val.value.failure_module) return false
	const isCurrent = captureFlowTarget(editor)
	let module: FlowModule = {
		id: 'failure',
		value: { type: 'identity' }
	}
	let state: FlowModuleState = {
		schema: emptySchema(),
		previewResult: NEVER_TESTED_THIS_FAR
	}

	if (inlineScript) {
		;[module, state] = await createInlineScriptModule(
			inlineScript.language,
			'failure',
			inlineScript.subkind,
			'failure'
		)
	} else if (wsScript) {
		;[module, state] = await pickScript(
			wsScript.path,
			wsScript.summary,
			module.id,
			wsScript.hash,
			undefined,
			workspace
		)
	}

	if (!isCurrent()) return false
	// Either picker can fill the single handler slot while the schema loads.
	const flow = flowStore.val
	if (!flow?.value || flow.value.failure_module) return false
	push(history, flow)
	flow.value.failure_module = module
	flowStateStore.val[module.id] = state
	return true
}

/** Create a new FlowModule without inserting it into any array. */
export async function createNewModule(
	flowStore: StateStore<OpenFlow>,
	flowStateStore: StateStore<FlowState>,
	kind: InsertKind,
	wsScript?: { path: string; summary: string; hash: string | undefined },
	wsFlow?: { path: string; summary: string },
	inlineScript?: InlineScript,
	agentPath?: string,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string,
	disableAi?: boolean
): Promise<FlowModule> {
	const states = flowStateStore.val
	let module = emptyModule(states, flowStore.val, kind == 'flow')
	let state = emptyFlowModuleState()
	states[module.id] = state
	if (wsFlow) {
		;[module, state] = await pickFlow(wsFlow.path, wsFlow.summary, module.id, workspace)
	} else if (wsScript) {
		;[module, state] = await pickScript(
			wsScript.path,
			wsScript.summary,
			module.id,
			wsScript.hash,
			kind,
			workspace
		)
	} else if (kind == 'forloop') {
		;[module, state] = await createLoop(module.id, !disableAi)
	} else if (kind == 'whileloop') {
		;[module, state] = await createWhileLoop(module.id)
	} else if (kind == 'branchone') {
		;[module, state] = await createBranches(module.id)
	} else if (kind == 'branchall') {
		;[module, state] = await createBranchAll(module.id)
	} else if (kind == 'aidecision') {
		;[module, state] = await createAiDecision(module.id)
	} else if (kind == 'aiagent') {
		;[module, state] = await createAiAgent(
			module.id,
			agentPath,
			flowStore.val.value?.chat_input_enabled ?? false,
			workspace
		)
	} else if (inlineScript) {
		const { language, kind, subkind, summary } = inlineScript
		;[module, state] = await createInlineScriptModule(language, kind, subkind, module.id, summary)
		if (kind == 'trigger') {
			module.summary = 'Trigger'
		} else if (kind == 'approval') {
			module.summary = 'Approval'
		}
	}
	states[module.id] = state

	if (kind == 'approval') {
		module.suspend = stepSettingDefaults('suspend')
	} else if (kind == 'trigger') {
		module.stop_after_if = stepSettingDefaults('early-stop', 'trigger')
	} else if (kind == 'end') {
		module.summary = 'Terminate flow'
		module.stop_after_if = stepSettingDefaults('early-stop', 'end')
	}

	return module
}

/** Create a module and splice it into `modules`, as a step or as one of an agent's tools. */
export async function insertNewModuleAtIndex(
	flowStore: StateStore<OpenFlow>,
	flowStateStore: StateStore<FlowState>,
	modules: FlowModule[] | AgentTool[],
	index: number,
	kind: InsertKind,
	wsScript?: { path: string; summary: string; hash: string | undefined },
	wsFlow?: { path: string; summary: string },
	inlineScript?: InlineScript,
	toolKind?: SpecialToolKind | 'flowmoduleTool',
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string,
	disableAi?: boolean
): Promise<FlowModule[] | AgentTool[]> {
	const module = await createNewModule(
		flowStore,
		flowStateStore,
		kind,
		wsScript,
		wsFlow,
		inlineScript,
		undefined,
		workspace,
		disableAi
	)

	if (!modules) return [module]

	if (toolKind === 'mcpTool') {
		// Create MCP AgentTool
		const mcpTool = createMcpTool(module.id)
		;(modules as AgentTool[]).splice(index, 0, mcpTool)
		return modules as AgentTool[]
	} else if (toolKind === 'websearchTool') {
		// Create Websearch AgentTool
		const websearchTool = createWebsearchTool(module.id)
		;(modules as AgentTool[]).splice(index, 0, websearchTool)
		return modules as AgentTool[]
	} else if (toolKind === 'questionTool') {
		;(modules as AgentTool[]).splice(index, 0, createQuestionTool(module.id))
		return modules as AgentTool[]
	} else if (toolKind === 'aiAgentTool') {
		// Create AI Agent tool (nested agent)
		const aiAgentTool = createAiAgentTool(module.id, await newWorkspaceAgentProvider(workspace))
		flowStateStore.val[module.id] = await loadFlowModuleState(
			agentToolToFlowModule(aiAgentTool),
			workspace
		)
		;(modules as AgentTool[]).splice(index, 0, aiAgentTool)
		return modules as AgentTool[]
	} else if (toolKind === 'aiDecisionTool') {
		const aiDecisionTool = createAiDecisionTool(module.id)
		flowStateStore.val[module.id] = await loadFlowModuleState(
			agentToolToFlowModule(aiDecisionTool),
			workspace
		)
		;(modules as AgentTool[]).splice(index, 0, aiDecisionTool)
		return modules as AgentTool[]
	} else if (toolKind === 'flowmoduleTool') {
		const agentTool = newFlowModuleAgentTool(module)
		;(modules as AgentTool[]).splice(index, 0, agentTool)
		return modules as AgentTool[]
	} else {
		// Standard FlowModule insertion
		modules.splice(index, 0, module)
		return modules
	}
}

/**
 * Add one tool to an agent's `tools`, from the picker's detail, and return its id. Shared by the
 * flow graph and the agent editor, which hold the same tools in different stores.
 */
export async function insertAgentTool(
	flowStore: StateStore<OpenFlow>,
	flowStateStore: StateStore<FlowState>,
	agentValue: { tools?: AgentTool[] },
	detail: { kind: string; script?: any; flow?: any; inlineScript?: any },
	workspace?: string,
	disableAi?: boolean
): Promise<string | undefined> {
	// `tools` is optional, so a module authored without it starts undefined here and would
	// silently swallow its first tool.
	agentValue.tools ??= []
	const tools = agentValue.tools
	await insertNewModuleAtIndex(
		flowStore,
		flowStateStore,
		tools,
		tools.length,
		detail.kind as InsertKind,
		detail.script,
		detail.flow ? { path: detail.flow.path, summary: detail.flow.summary } : undefined,
		detail.inlineScript,
		(SPECIAL_TOOL_KINDS as readonly string[]).includes(detail.kind)
			? (detail.kind as SpecialToolKind)
			: 'flowmoduleTool',
		workspace,
		disableAi
	)
	return tools[tools.length - 1]?.id
}
