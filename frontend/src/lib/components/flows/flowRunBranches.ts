import { capitalize } from '$lib/utils/capitalize'
import type { FlowValue, Job } from '$lib/gen'
import { isSensitiveLabel, type InputSchema } from '../runs/inputFields'
import { isSecretProp } from '../job_args'
import { operators, parseComparison, type Comparison } from './content/branchComparison'

/** Use names from the version that ran. A draft can rename or reorder branches. */
export function chosenBranches(job: Job | undefined): Map<string, string> {
	const taken = new Map<string, string>()
	const modules = job?.raw_flow?.modules
	if (!modules) return taken
	for (const step of job?.flow_status?.modules ?? []) {
		const path = step.branch_chosen
		if (!step.id || !path || step.skipped) continue
		const route = modules.find((m) => m.id === step.id)?.value
		if (route?.type !== 'branchone') continue
		if (path.type === 'default') taken.set(step.id, 'Otherwise')
		else if (path.branch != null) {
			taken.set(step.id, route.branches[path.branch]?.summary || `Branch ${path.branch + 1}`)
		}
	}
	return taken
}

export function onlyBranch(paths: Map<string, string>): string | undefined {
	return paths.size === 1 ? paths.values().next().value : undefined
}

const opposite: Record<Comparison['operator'], Comparison['operator']> = {
	'>': '<=',
	'<=': '>',
	'<': '>=',
	'>=': '<',
	'===': '!==',
	'!==': '==='
}

function numericInput(expression: string, schema?: InputSchema) {
	const condition = parseComparison(expression)
	if (condition?.kind !== 'number' || !condition.path.startsWith('flow_input.')) return
	const key = condition.path.slice('flow_input.'.length)
	const field = schema?.properties?.[key]
	if (
		!field ||
		isSecretProp(field) ||
		field.format?.startsWith('resource') ||
		!['number', 'integer'].includes(field.type ?? '')
	)
		return
	const title = field.title?.trim() || key
	if (isSensitiveLabel(key) || isSensitiveLabel(title)) return
	return { key, title, condition }
}

// A condition describes the definition. Never read or evaluate an item's value here.
function itemRule(expression: string) {
	const condition = parseComparison(expression.replace('flow_input.iter.value.', 'flow_input.'))
	if (!condition) return
	const key = condition.path.slice('flow_input.'.length)
	if (isSensitiveLabel(key) || isSensitiveLabel(condition.text)) return
	const equality = condition.operator === '===' || condition.operator === '!=='
	if (condition.kind !== 'number' && !equality) return
	if (condition.kind === 'string' && !/^[\p{L}][\p{L} _-]{0,20}$/u.test(condition.text)) return
	const operator = equality
		? condition.operator === '==='
			? 'is'
			: 'is not'
		: operators.find((op) => op.value === condition.operator)?.label
	const field = capitalize(key.replaceAll('_', ' '))
	if (operator) return `${field} ${operator} ${condition.text}`
}

export function branchRule(expression: string, schema?: InputSchema): string | undefined {
	if (expression.startsWith('flow_input.iter.value.')) return itemRule(expression)
	const input = numericInput(expression, schema)
	if (!input) return
	const comparison = operators.find((op) => op.value === input.condition.operator)
	if (comparison) return `${input.title} ${comparison.label} ${input.condition.text}`
}

// A missing value or a falsy string is not a recorded "no". Only use a
// direct boolean flag from the item that took this fallback.
export function otherwiseItemReason(expression: string | undefined, item: unknown) {
	const key = expression?.trim().match(/^flow_input\.iter\.value\.([a-zA-Z_]\w*)$/)?.[1]
	if (!key || isSensitiveLabel(key) || !item || typeof item !== 'object') return
	if (!Object.hasOwn(item, key) || item[key] !== false) return
	return `${capitalize(key.replaceAll('_', ' '))} · No`
}

/** A recorded decision needs the schema and conditions of the version that ran. */
export function branchExplanation(job: Job, id: string, schema?: InputSchema): string | undefined {
	if (
		!schema?.properties ||
		job.raw_flow?.preprocessor_module ||
		job.flow_status?.preprocessor_module
	)
		return
	const step = job.raw_flow?.modules.find((m) => m.id === id)?.value
	const chosen = job.flow_status?.modules?.find((m) => m.id === id)?.branch_chosen
	if (step?.type !== 'branchone' || !chosen) return
	const otherwise = chosen.type === 'default'
	const index = otherwise ? 0 : chosen.branch
	if (index == null || !step.branches[index] || (otherwise && step.branches.length !== 1)) return
	const input = numericInput(step.branches[index].expr, schema)
	if (!input) return
	const { key, condition } = input
	const value = job.args?.[key]
	if (typeof value !== 'number' || !Number.isFinite(value)) return
	// A later branch is reachable only if all earlier conditions failed.
	for (const prior of step.branches.slice(0, index)) {
		const earlier = numericInput(prior.expr, schema)
		if (!earlier || earlier.key !== key) return
		const comparison = operators.find((op) => op.value === earlier.condition.operator)
		if (!comparison || comparison.matches(value, Number(earlier.condition.text))) return
	}
	const operator = otherwise ? opposite[condition.operator] : condition.operator
	const comparison = operators.find((op) => op.value === operator)
	const limit = Number(condition.text)
	if (comparison?.matches(value, limit)) return `${value} ${comparison.label} ${limit}`
}

/** Predicts the first top-level decision from the editor's draft and test inputs. */
export function draftBranchMatch(
	flow: FlowValue,
	schema: InputSchema | undefined,
	args: Record<string, unknown> | undefined
): { id: string; branch: number; reason: string } | undefined {
	const first = flow.modules?.[0]
	const step = first?.value
	if (
		!first ||
		step?.type !== 'branchone' ||
		!schema?.properties ||
		flow.preprocessor_module ||
		flow.skip_expr ||
		flow.early_return ||
		flow.chat_input_enabled ||
		first.skip_if ||
		first.mock?.enabled
	)
		return
	for (const [index, branch] of step.branches.entries()) {
		const input = numericInput(branch.expr, schema)
		const comparison = operators.find((op) => op.value === input?.condition.operator)
		const value = input && args?.[input.key]
		const limit = Number(input?.condition.text)
		if (
			!input ||
			!comparison ||
			typeof value !== 'number' ||
			!Number.isFinite(value) ||
			!Number.isFinite(limit)
		)
			return
		if (comparison.matches(value, limit))
			return { id: first.id, branch: index + 1, reason: `${value} ${comparison.label} ${limit}` }
	}
	if (step.branches.length === 1) {
		const input = numericInput(step.branches[0].expr, schema)!
		const value = args![input.key] as number
		const comparison = operators.find((op) => op.value === opposite[input.condition.operator])!
		return {
			id: first.id,
			branch: 0,
			reason: `${value} ${comparison.label} ${Number(input.condition.text)}`
		}
	}
	if (step.branches.length > 1)
		return { id: first.id, branch: 0, reason: 'none of the conditions match' }
}
