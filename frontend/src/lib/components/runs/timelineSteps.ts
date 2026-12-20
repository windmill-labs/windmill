import type { FlowModule, FlowModuleValue } from '$lib/gen'
import type { GraphModuleState } from '../graph/model'
import { dfs } from '../flows/dfs'
import { isAuthoredStep } from '../flows/flowTree'

export type TimelineStep = {
	id: string
	parent?: string
	loop?: string
	branches?: (string | undefined)[]
	type: FlowModuleValue['type']
	suspend?: boolean
	/** Shown in place of the id. */
	label?: string
	/** The fixed sleep of the step before it, in seconds. */
	sleepBefore?: number
	/** An inline script with a concurrency limit, which can be held back. */
	limited?: boolean
}

export function timelineSteps(modules: FlowModule[], inspect = true): TimelineStep[] {
	const ancestors = new Map<FlowModule[], { parent: string; loop?: string }>()
	const steps = dfs(
		modules,
		(step, siblings, branches) => {
			const context = ancestors.get(siblings)
			const id = step.id
			const type = step.value.type
			const loop = type === 'forloopflow' || type === 'whileloopflow' ? id : context?.loop
			for (const children of branches) ancestors.set(children, { parent: id, loop })
			if (inspect && !isAuthoredStep(step)) return
			return {
				id,
				type,
				branches:
					step.value.type === 'branchall'
						? step.value.branches.map((b) => b.summary?.trim())
						: undefined,
				suspend: step.suspend != null,
				label: inspect ? step.summary || undefined : undefined,
				...context
			}
		},
		{ skipToolNodes: true }
	)
	return steps.filter((step) => step !== undefined)
}

// Timeline bars are sorted by start time. A parallel job's position in that list
// need not match its branch or iteration in the flow.
export function timedMember(
	step: TimelineStep,
	state: GraphModuleState | undefined,
	jobId: string
) {
	const index = state?.flow_jobs?.indexOf(jobId) ?? -1
	if (index < 0 || !state) return
	const name = step.branches?.[index] || state.flow_jobs_labels?.[index]
	const label = step.branches
		? name || `Branch ${index + 1}`
		: name
			? `#${index + 1} · ${name}`
			: `Iteration ${index + 1}`
	return {
		index,
		label,
		failed: state.flow_jobs_success?.[index] === false,
		selected:
			state.selectedForloop === jobId && (!step.branches || state.selectedForLoopSetManually)
	}
}

// Kept iterations and jobs that haven't started have no bar of their own.
export function iterationTimings<T extends { id: string }>(
	rows: T[],
	selected: string | undefined,
	expanded: boolean
) {
	const current = selected ? rows.find((row) => row.id === selected) : undefined
	const collapsible = !!selected && rows.length > (current ? 1 : 0)
	const allTimes = collapsible && expanded
	const subItems = !selected || allTimes ? rows : current ? [current] : []
	return { current, collapsible, allTimes, subItems }
}
