import type { FlowModule, FlowValue } from '$lib/gen'
import { collectFlowNodes, findModuleInFlow } from '../flowTree'

/** How a sentence names a step: its summary in quotes, else its id. */
export function stepName(flow: FlowValue, stepId: string): string {
	const summary = findModuleInFlow(flow, stepId)?.summary?.trim()
	return summary ? `“${summary}”` : `step ${stepId}`
}

/** A prefix of the flow with the target included. An absent or ambiguous target cannot run. */
export function throughStep(flow: FlowValue, stepId: string) {
	const matches = collectFlowNodes({ modules: flow.modules }).filter(
		({ module }) => module.id === stepId
	)
	if (!stepId || matches.length !== 1) return

	let conditional = false
	let allBranches = false
	let forLoop = false
	let whileLoop = false
	function prefix(modules: FlowModule[]): FlowModule[] {
		for (const [i, step] of modules.entries()) {
			if (step.id === stepId) return modules.slice(0, i + 1)
			const { value } = step
			if (value.type === 'forloopflow' || value.type === 'whileloopflow') {
				const body = prefix(value.modules)
				if (!body.length) continue
				const loop = { ...step, value: { ...value, modules: body } }
				if (loop.value.type === 'whileloopflow') {
					// The omitted suffix can contain the loop's only exit. Bound skipped failures too.
					whileLoop = true
					loop.stop_after_if = { expr: 'true', skip_if_stopped: false }
					loop.value.max_iterations = 1
				} else {
					forLoop = true
				}
				return [...modules.slice(0, i), loop]
			}
			if (value.type === 'branchone' || value.type === 'branchall') {
				// Preserve predicate order and branch indices. A different match must run no steps.
				const trim = <T extends { modules: FlowModule[] }>(b: T) => ({
					...b,
					modules: prefix(b.modules)
				})
				const selected =
					value.type === 'branchone'
						? { ...value, branches: value.branches.map(trim), default: prefix(value.default) }
						: { ...value, branches: value.branches.map(trim) }
				if (
					!(selected.type === 'branchone' && selected.default.length) &&
					!selected.branches.some((b) => b.modules.length)
				)
					continue
				if (value.type === 'branchone') conditional = true
				else allBranches = true
				return [...modules.slice(0, i), { ...step, value: selected }]
			}
		}
		return []
	}

	const modules = prefix(flow.modules)
	if (!modules.length) return
	const step = matches[0].module
	const target = step.value.type
	const name = stepName(flow, stepId)
	const scope = forLoop
		? conditional
			? ' for each item that takes this path'
			: ' for each item'
		: conditional
			? ' if this path is taken'
			: ' with the flow inputs'
	return {
		value: { ...flow, modules },
		description: [
			`Run from the start through ${name}${scope}.`,
			whileLoop && 'Run one pass of the while loop.',
			allBranches && 'Skip the other paths in the surrounding group.',
			target === 'branchall' && 'Run every branch in this step.',
			target === 'branchone' && 'Run the branch selected by its conditions.',
			(target === 'whileloopflow' || target === 'forloopflow') && 'Run the entire loop.'
		]
			.filter(Boolean)
			.join(' ')
	}
}
