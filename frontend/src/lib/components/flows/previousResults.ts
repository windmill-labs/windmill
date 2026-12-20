import type { Schema } from '$lib/common'
import type { FlowModule, OpenFlow } from '$lib/gen'
import { schemaToObject } from '$lib/schema'
import { tokenizer, tokTypes as tt, type Token } from 'acorn'
import type { FlowState } from './flowState'
import { NEVER_TESTED_THIS_FAR } from './models'
import {
	collectDescendantFlowModules,
	getChildModuleBranches,
	getModuleArrayContainer
} from './flowTree'

export type PickableProperties = {
	flow_input: Object
	loopDepth?: number
	priorIds: Record<string, any>
	previousId: string | undefined
	hasResume: boolean
	flow_env?: Record<string, any>
}

type StepPropPicker = {
	pickableProperties: PickableProperties
	extraLib: string
}

type ModuleBranches = FlowModule[][]

export function dfs(
	id: string | undefined,
	flow: OpenFlow,
	getParents: boolean = true
): FlowModule[] {
	return dfsByModule(id, flow.value.modules, getParents)
}

export function dfsByModule(
	id: string | undefined,
	modules: FlowModule[],
	getParents: boolean = true
): FlowModule[] {
	if (id === undefined) {
		return []
	}

	function rec(id: string, moduleBranches: ModuleBranches): FlowModule[] | undefined {
		for (let modules of moduleBranches) {
			for (const [i, module] of modules.entries()) {
				if (module.id === id) {
					return getParents ? [module] : modules.slice(0, i + 1).reverse()
				} else {
					const submodules = getChildModuleBranches(module)

					if (submodules) {
						let found: FlowModule[] | undefined = rec(id, submodules)

						if (found) {
							return getParents ? [...found, module] : [...found, ...modules.slice(0, i).reverse()]
						}
					}
				}
			}
		}
		return undefined
	}

	return rec(id, [modules]) ?? []
}

function getFlowInput(
	parentModules: FlowModule[],
	flowState: FlowState,
	args: any,
	schema: Schema
): Object {
	const input: Record<string, unknown> = { ...schemaToObject(schema, args) }
	// Only the iteration chain belongs to the selected run. The rest of its arguments
	// are a snapshot of the flow inputs before the user's edits.
	const iterations: unknown[] = []
	let selected: Record<string, unknown> | undefined
	let key = 'iter'
	for (const { id, value } of parentModules) {
		if (value.type !== 'forloopflow' && value.type !== 'whileloopflow') continue
		if (selected?.[key] === undefined) {
			selected = flowState[id]?.previewArgs
			key = 'iter'
		}
		iterations.push(selected?.[key] ?? { value: "Iteration's value", index: "Iteration's index" })
		key += '_parent'
	}

	// Match the worker's insert_iter_arg, including user inputs named iter or iter_parent.
	function insert(key: string, value: unknown) {
		if (Object.hasOwn(input, key)) insert(`${key}_parent`, input[key])
		input[key] = value
	}
	for (const iteration of iterations.reverse()) insert('iter', iteration)
	return input
}

function getPreviousModules(id: string, flow: OpenFlow, include_node: boolean): FlowModule[] {
	const df = dfs(id, flow, false)
	if (!include_node) {
		df.shift()
	}
	return df.flatMap((module) => {
		const children = collectDescendantFlowModules(module)
		return children.some((child) => child.id === id) ? [module] : [module, ...children]
	})
}

export function getPreviousIds(id: string, flow: OpenFlow, include_node: boolean): string[] {
	return getPreviousModules(id, flow, include_node).map((module) => module.id)
}

// A computed key, or passing results as a whole, can read any preceding step.
export function* resultReferences(expr: string, all?: () => Iterable<string>): Iterable<string> {
	if (!expr.includes('results')) return
	let tokens: Token[]
	try {
		tokens = Array.from(tokenizer(expr, { ecmaVersion: 'latest' }))
	} catch {
		return // Still typing an expression.
	}
	const dot = (token?: Token) => token?.type === tt.dot || token?.type === tt.questionDot
	const text = (token: Token) =>
		'value' in token && typeof token.value === 'string' ? token.value : ''
	for (const [i, token] of tokens.entries()) {
		if (token.type !== tt.name || text(token) !== 'results' || dot(tokens[i - 1])) continue
		const next = tokens[i + 1]
		const key = tokens[i + 2]
		const bracket = next?.type === tt.questionDot ? i + 2 : i + 1
		if (dot(next) && key?.type === tt.name) yield text(key)
		else if (
			tokens[bracket]?.type === tt.bracketL &&
			tokens[bracket + 1]?.type === tt.string &&
			tokens[bracket + 2]?.type === tt.bracketR
		) {
			yield text(tokens[bracket + 1])
		} else if (all) {
			yield* all()
			return
		}
	}
}

function priorResults(steps: FlowModule[], state: FlowState): Record<string, unknown> {
	return Object.fromEntries(
		steps
			.map(({ id, mock }) => {
				const value = state[id]?.previewResult
				const result = value === NEVER_TESTED_THIS_FAR ? undefined : value
				return [id, mock?.enabled ? (mock.return_value ?? null) : result]
			})
			.reverse()
	)
}

// Keep untested steps in editor completions without passing a made-up result to a test.
function resultsForEditor(results: Record<string, unknown>) {
	return JSON.stringify(results, (_, value) => (value === undefined ? {} : value))
}

export function getFailureStepPropPicker(flowState: FlowState, flow: OpenFlow, args: any) {
	const priorIds = priorResults(flow.value.modules, flowState)

	const flowInput = getFlowInput(
		dfs(flow.value.modules?.[0]?.id, flow),
		flowState,
		args,
		flow.schema as Schema
	)

	return {
		pickableProperties: {
			flow_input: schemaToObject(flow.schema as any, args),
			priorIds: priorIds,
			previousId: undefined,
			hasResume: false,
			flow_env: flow.value.flow_env
		},
		extraLib: `
/**
* Error object
*/
declare const error: {
	message: string
	name: string
	stack: string
	step_id: string
}

/**
* result by id
*/
declare const results = ${resultsForEditor(priorIds)}

/**
* flow input as an object
*/
declare const flow_input = ${JSON.stringify(flowInput)};

${
	flow.value.flow_env
		? `
/**
* flow environment variables
*/
declare const flow_env = ${JSON.stringify(flow.value.flow_env)};
`
		: ''
}
		`
	}
}

export function getStepPropPicker(
	flowState: FlowState,
	parentModule: FlowModule | undefined,
	previousModule: FlowModule | undefined,
	id: string,
	flow: OpenFlow,
	args: any,
	include_node: boolean
): StepPropPicker {
	const parents = dfs(parentModule?.id, flow)
	const flowInput = getFlowInput(parents, flowState, args, flow.schema as Schema)

	const previous = getPreviousModules(id, flow, include_node)
	const priorIds = priorResults(previous, flowState)

	const pickableProperties = {
		flow_input: flowInput,
		loopDepth: parents.filter(({ value }) => value.type === 'forloopflow' || value.type === 'whileloopflow').length,
		priorIds: priorIds,
		previousId: previous[0]?.id,
		hasResume: previousModule?.suspend != undefined,
		flow_env: flow.value.flow_env
	}

	if (pickableProperties.hasResume) {
		pickableProperties['approvers'] = 'The list of approvers'
	}

	return {
		extraLib: buildExtraLib(
			flowInput,
			priorIds,
			previousModule?.suspend != undefined,
			previousModule?.id,
			flow.value.flow_env
		),
		pickableProperties
	}
}

export function buildExtraLib(
	flowInput: Record<string, any>,
	results: Record<string, any>,
	resume: boolean,
	previousId: string | undefined,
	flowEnv?: Record<string, any>
): string {
	return `
/**
* get variable (including secret) at path
* @param {string} path - path of the variable (e.g: f/examples/secret)
*/
declare function variable(path: string): string;

/**
* get resource at path
* @param {string} path - path of the resource (e.g: f/examples/my_resource)
*/
declare function resource(path: string): any;

/**
* flow input as an object
*/
declare const flow_input = ${JSON.stringify(flowInput)};

/**
* static params of this same step
*/
declare const params: any;

/**
 * result by id
 */
declare const results = ${resultsForEditor(results)};

/**
 * Result of the previous step
 */
declare const previous_result: ${previousId ? JSON.stringify(results[previousId]) : 'any'};

${
	flowEnv
		? `
/**
 * flow environment variables
 */
declare const flow_env = ${JSON.stringify(flowEnv)};
`
		: ''
}

${
	resume
		? `
/**
 * resume payload
 */
declare const resume: any

/**
 * The list of approvers separated by ,
 */
declare const approvers: string
`
		: ''
}
`
}

export function buildPrefixRegex(words: string[]): Array<{ regex: RegExp; word: string }> {
	return words.map((word) => {
		const prefixes: string[] = []
		for (let i = 1; i <= word.length; i++) {
			prefixes.push(word.slice(0, i) + '$')
		}
		prefixes.push(word + '\\.')
		prefixes.push(word + '\\[')

		return {
			regex: new RegExp(`^(${prefixes.join('|')}).*`),
			word
		}
	})
}

export function filterNestedObject(obj: any, nestedKeys: string[]) {
	if (nestedKeys.length === 0) return {}
	if (nestedKeys.length === 1) {
		if (nestedKeys[0] === '') {
			return obj
		}

		return Object.fromEntries(Object.entries(obj).filter(([key]) => key.startsWith(nestedKeys[0])))
	}
	const [key, ...rest] = nestedKeys
	if (obj && typeof obj === 'object' && key in obj) {
		const result = {}
		result[key] = filterNestedObject(obj[key], rest)
		return result
	}
	return {}
}

/**
 * Get the ID of the previous module within the same container (loop or branch)
 * based on the same logic used in FlowModuleWrapper.svelte
 */
export function getPreviousModule(moduleId: string, flow: OpenFlow): FlowModule | undefined {
	const container = getModuleArrayContainer(flow.value, moduleId)
	if (!container || container.index === 0) {
		return undefined
	}

	for (let i = container.index - 1; i >= 0; i--) {
		const mod = container.modules[i]
		const toolType = (mod.value as any)?.tool_type
		if (toolType === undefined || toolType === 'flowmodule') {
			return mod
		}
	}
	return undefined
}
