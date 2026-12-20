import { deepEqual } from 'fast-equals'
import type { FlowModule, InputTransform } from '$lib/gen'
import { getChildModuleBranches } from './flowTree'
import { operators, parseComparison } from './content/branchComparison'
import { directInputSource } from './propPicker/pickList'

/** Only show numeric thresholds. Arbitrary expressions can contain private values. */
export function describeConditionChange(before: FlowModule, after: FlowModule): string {
	const from = before.value
	const to = after.value
	if (from.type !== 'branchone' || to.type !== 'branchone') return ''
	if (from.branches.length !== to.branches.length) return 'Conditions changed'
	const changed = to.branches.filter((branch, i) => branch.expr !== from.branches[i].expr)
	if (!changed.length) return ''
	if (changed.length === 1) {
		const index = to.branches.indexOf(changed[0])
		const oldRule = parseComparison(from.branches[index].expr)
		const newRule = parseComparison(changed[0].expr)
		if (
			oldRule?.kind === 'number' &&
			newRule?.kind === 'number' &&
			oldRule.path === newRule.path &&
			oldRule.operator === newRule.operator
		) {
			const comparison = `${oldRule.path.split('.').at(-1)} ${oldRule.operator}`
			return `${comparison} ${oldRule.text} → ${comparison} ${newRule.text}`
		}
	}
	return 'Conditions changed'
}

/** A job's flow comes back with each unset static input as `value: null`, where the editor leaves
 *  the value out. Both run the same, so a comparison reads them as one. */
export function withoutUnsetStaticValue<T>(field: T): T {
	const input = field as { type?: unknown; value?: unknown } | null | undefined
	if (typeof input !== 'object' || input?.type !== 'static' || input.value != null) return field
	const { value: _value, ...rest } = input
	return rest as T
}

export function describeStepChange(before: FlowModule, after: FlowModule): string {
	const from = before.value
	const to = after.value
	const details: string[] = []
	const condition = describeConditionChange(before, after)
	if (condition) details.push(condition)
	if (
		reviewScope(before, after) === 'settings' &&
		!deepEqual(getChildModuleBranches(before).map(ids), getChildModuleBranches(after).map(ids))
	) {
		details.push('Step order changed')
	}
	if ('input_transforms' in from && 'input_transforms' in to) {
		const keys = new Set([
			...Object.keys(from.input_transforms ?? {}),
			...Object.keys(to.input_transforms ?? {})
		])
		const names = [...keys].filter(
			(key) =>
				!deepEqual(
					withoutUnsetStaticValue(from.input_transforms?.[key]),
					withoutUnsetStaticValue(to.input_transforms?.[key])
				)
		)
		if (names.length === 1) details.push(`Changed input · ${names[0]}`)
		else if (names.length) details.push(`${names.length} inputs changed`)
	}
	if (from.type === 'rawscript' && to.type === 'rawscript' && from.content !== to.content) {
		details.push('Code changed')
	}
	if (before.summary !== after.summary) details.push('Renamed')
	return details.join(' · ')
}

/** A container owns sibling order. Its children still have independent edits. */
export function reviewScope(before: FlowModule | null, after: FlowModule | null) {
	const from = before && getChildModuleBranches(before)
	const to = after && getChildModuleBranches(after)
	if (!from?.length && !to?.length) return 'step'
	if (
		!before ||
		!after ||
		before.value.type !== after.value.type ||
		before.value.type === 'aiagent' ||
		!deepEqual(from?.map(members), to?.map(members))
	)
		return 'subtree'
	return 'settings'
}

function ids(modules: FlowModule[]) {
	return modules.map((step) => step.id)
}

function members(modules: FlowModule[]) {
	return ids(modules).sort()
}

function keepChildren(order: FlowModule[], children: FlowModule[]) {
	if (order.every((step, i) => step.id === children[i].id)) return children
	const byId = new Map(children.map((step) => [step.id, step]))
	return order.map((step) => byId.get(step.id)!)
}

/** A settings diff needs the branch layout, but each child's values have their own review. */
export function settingsForDiff(step: FlowModule) {
	const value = step.value
	if (value.type === 'branchone' || value.type === 'branchall') {
		return {
			...step,
			value: {
				...value,
				...(value.type === 'branchone' && { default: ids(value.default) }),
				branches: value.branches.map((branch) => ({ ...branch, modules: ids(branch.modules) }))
			}
		}
	}
	if (value.type === 'forloopflow' || value.type === 'whileloopflow') {
		return { ...step, value: { ...value, modules: ids(value.modules) } }
	}
	return step
}

/** Apply only the reviewed settings, retaining the target's nested steps. */
export function reviewedStep(source: FlowModule, target: FlowModule): FlowModule {
	if (reviewScope(source, target) !== 'settings') return source
	const value = source.value
	const kept = target.value
	if (value.type === 'branchone' && kept.type === 'branchone') {
		return {
			...source,
			value: {
				...value,
				default: keepChildren(value.default, kept.default),
				branches: value.branches.map((b, i) => ({
					...b,
					modules: keepChildren(b.modules, kept.branches[i].modules)
				}))
			}
		}
	}
	if (value.type === 'branchall' && kept.type === 'branchall') {
		return {
			...source,
			value: {
				...value,
				branches: value.branches.map((b, i) => ({
					...b,
					modules: keepChildren(b.modules, kept.branches[i].modules)
				}))
			}
		}
	}
	if (
		(value.type === 'forloopflow' || value.type === 'whileloopflow') &&
		(kept.type === 'forloopflow' || kept.type === 'whileloopflow')
	)
		return { ...source, value: { ...value, modules: keepChildren(value.modules, kept.modules) } }
	return source
}

type Difference = { label: string; before: string; after: string }
type ScriptStep = Extract<FlowModule['value'], { type: 'rawscript' }>

function readableCondition(expr: string) {
	const comparison = parseComparison(expr)
	if (!comparison) return expr || 'No condition'
	const op = operators.find((o) => o.value === comparison.operator)
	const field = directInputSource(comparison.path) ?? comparison.path
	const value = comparison.kind === 'string' ? JSON.stringify(comparison.text) : comparison.text
	return `${field} ${op?.label} ${value}`
}

function inputLabel(transform?: InputTransform) {
	if (!transform) return 'Not connected'
	if (transform.type === 'static') return JSON.stringify(transform.value, null, 2) ?? 'Not set'
	if (transform.type === 'javascript')
		return directInputSource(transform.expr) ?? `Expression · ${transform.expr}`
	return JSON.stringify(transform, null, 2)
}

// Only replace the full comparison if the reader can account for the entire change.
// Extra settings (even when mixed with a simple edit) must remain visible by default.
export function stepDifferences(before: FlowModule, after: FlowModule, settingsOnly = false) {
	const rows: Difference[] = []
	let code: { before: string; after: string; language: ScriptStep['language'] } | undefined
	const from = settingsOnly ? reviewedStep(before, after) : before
	const value = { ...from.value }
	const to = after.value
	if (from.summary !== after.summary) {
		rows.push({
			label: 'Step name',
			before: from.summary ?? 'Untitled',
			after: after.summary ?? 'Untitled'
		})
	}
	if (
		value.type === 'branchone' &&
		to.type === 'branchone' &&
		value.branches.length === to.branches.length
	) {
		value.branches = value.branches.map((branch, i) => {
			const next = to.branches[i]
			if (branch.expr !== next.expr) {
				rows.push({
					label: next.summary || `Condition ${i + 1}`,
					before: readableCondition(branch.expr),
					after: readableCondition(next.expr)
				})
			}
			return { ...branch, expr: next.expr }
		})
	}
	if (value.type === 'rawscript' && to.type === 'rawscript' && value.content !== to.content) {
		code = { before: value.content, after: to.content, language: to.language }
		value.content = to.content
	}
	if ('input_transforms' in value && 'input_transforms' in to) {
		for (const key of new Set([
			...Object.keys(value.input_transforms ?? {}),
			...Object.keys(to.input_transforms ?? {})
		])) {
			const left = value.input_transforms?.[key]
			const right = to.input_transforms?.[key]
			if (deepEqual(left, right)) continue
			if (left && right && left.type === right.type) {
				if (
					left.type === 'static' &&
					!deepEqual({ ...left, value: undefined }, { ...right, value: undefined })
				)
					return
				if (
					left.type === 'javascript' &&
					!deepEqual({ ...left, expr: undefined }, { ...right, expr: undefined })
				)
					return
			}
			rows.push({ label: `Input · ${key}`, before: inputLabel(left), after: inputLabel(right) })
		}
		value.input_transforms = to.input_transforms
	}
	if ((!rows.length && !code) || rows.some((row) => row.before === row.after)) return
	if (deepEqual({ ...from, summary: after.summary, value }, { ...after, summary: after.summary }))
		return { rows, code }
}
