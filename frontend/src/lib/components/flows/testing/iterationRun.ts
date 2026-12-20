import type { FlowModule, FlowStatusModule, Job, RestartedFrom } from '$lib/gen'
import type { DurationStatus, GraphModuleState } from '$lib/components/graph'
import { isObject } from '$lib/utils'
import { collectDescendantFlowModules, collectFlowNodes, findModuleInFlow } from '../flowTree'
import { dfsByModule } from '../previousResults'
import type { IterationChoice } from './flowTestSession.svelte'

export type RunFailure = {
	id: string
	summary?: string
	message?: string
	iteration?: Extract<IterationChoice, { manuallySet: true }>
	itemLabel?: string
	innerItemLabel?: string
	items?: number
}

export type ResultRow = { label: string; text: string; failed: boolean; target?: RunFailure }

// Changing an outer item replaces its entire set of inner jobs. Only use nested
// job ids when their containing iteration is already the one being inspected.
export function iterationForFailure(
	target: RunFailure,
	job: Job | undefined,
	states: Record<string, GraphModuleState>
): RunFailure['iteration'] {
	const outer = target.iteration
	if (outer && states[outer.moduleId]?.selectedForloop !== outer.id) return outer
	for (const item of failedInnerItems(target, job, states)) {
		if (states[item.moduleId].selectedForloop !== item.id) return item
	}
}

function* failedInnerItems(
	target: RunFailure,
	job: Job | undefined,
	states: Record<string, GraphModuleState>
) {
	const parents = dfsByModule(target.id, job?.raw_flow?.modules ?? [])
		.slice(1)
		.reverse()
	for (const { id: moduleId, value } of parents) {
		if (value.type !== 'forloopflow' && value.type !== 'whileloopflow') continue
		if (target.iteration?.moduleId === moduleId) continue
		const loop = states[moduleId]
		const outcomes = loop?.flow_jobs_success
		const index = outcomes?.indexOf(false) ?? -1
		if (index < 0 || outcomes?.lastIndexOf(false) !== index) return
		const id = loop.flow_jobs?.[index]
		if (!id) return
		yield { id, moduleId, index, manuallySet: true as const }
	}
}

function scalarResult(item: unknown) {
	if (typeof item === 'string' && !item.startsWith('$res:') && !item.startsWith('$var:')) {
		return item.trim() || 'Empty'
	}
	if (typeof item === 'boolean' || typeof item === 'number') return String(item)
	if (item == null) return 'No value'
}

// The step's own status belongs to the whole group. Its selected job may have
// succeeded even when a later iteration stopped the flow.
export function selectedGroupJob(step: FlowModule, state: GraphModuleState) {
	const id = state.selectedForloop ?? state.job_id
	if (!id || !state.flow_jobs?.length) return
	const index = state.flow_jobs.indexOf(id)
	if (index < 0) return
	const branches = step.value.type === 'branchall' ? step.value.branches : undefined
	const scope: 'Branch' | 'Iteration' = branches ? 'Branch' : 'Iteration'
	const name = branches ? branches[index]?.summary : state.flow_jobs_labels?.[index]
	const label = `${scope} ${index + 1}${name ? ' · ' + name : ''}`
	const success = state.flow_jobs_success?.[index]
	const type = success == null ? state.memberType : success ? 'Success' : 'Failure'
	return {
		id,
		index,
		scope,
		name: name?.trim(),
		label,
		ready: state.job_id === id && !!type,
		type,
		duration: state.flow_jobs_duration?.duration_ms?.[index]
	}
}

export function groupResultRows(
	step: FlowModule,
	state: GraphModuleState,
	result: unknown,
	job?: Job
): ResultRow[] | undefined {
	if (
		!Array.isArray(result) ||
		!result.length ||
		result.length !== state.flow_jobs?.length ||
		result.length > 100
	)
		return
	const branches = step.value.type === 'branchall' ? step.value.branches : undefined
	const labels = branches?.map((branch) => branch.summary) ?? state.flow_jobs_labels
	// A partial restart can change the positions. Keep the actual output whenever
	// the labels cannot reliably be paired with the values.
	if (!labels?.some(Boolean) || labels.length !== result.length) return
	const rows: ResultRow[] = []
	for (const [i, value] of result.entries()) {
		const label = labels[i] || `${branches ? 'Branch' : 'Iteration'} ${i + 1}`
		const failed = state.flow_jobs_success?.[i] === false
		const error =
			failed && isObject(value) && isObject(value.error) ? value.error.message : undefined
		const nested =
			failed && !branches && job && state.flow_jobs_owner === job.id && Array.isArray(value)
				? iterationLeaf(job, step, value, i)?.message
				: undefined
		const text =
			typeof error === 'string'
				? error
				: (nested ?? scalarResult(value) ?? (failed ? 'Failed' : undefined))
		if (text == null) return
		rows.push({ label, text, failed })
	}
	return rows
}

export function groupedFailure(
	job: Job | undefined,
	failure: RunFailure | undefined,
	canInspect?: (id: string) => boolean
) {
	if (!failure || job?.type !== 'CompletedJob' || !Array.isArray(job.result)) return
	const parentId = failure.iteration?.moduleId ?? failure.id
	const parent = job.raw_flow?.modules.find((step) => step.id === parentId)
	const loop = parent?.value.type === 'forloopflow' || parent?.value.type === 'whileloopflow'
	const isContainer =
		loop || parent?.value.type === 'branchone' || parent?.value.type === 'branchall'
	const target =
		(isContainer && parentId === failure.id) || canInspect?.(failure.id) === false
			? undefined
			: failure
	return {
		message: failure.message,
		itemLabel: failure.innerItemLabel || failure.itemLabel,
		target,
		group: loop ? 'Iteration' : 'Branch',
		iterations: loop ? iterationResults(job, failure, canInspect) : undefined
	}
}

// A restart can leave the result and job lists out of alignment.
export function iterationResults(
	job: Job | undefined,
	failure: RunFailure | undefined,
	canInspect?: (id: string) => boolean
) {
	if (!failure || job?.type !== 'CompletedJob' || !Array.isArray(job.result)) return
	const moduleId = failure.iteration?.moduleId ?? failure.id
	const loop = job.flow_status?.modules?.find((m) => m.id === moduleId)
	const jobs = loop?.flow_jobs
	const labels = loop?.flow_jobs_labels
	const values: unknown[] = job.result
	if (
		!loop ||
		!jobs?.length ||
		jobs.length !== values.length ||
		(labels?.length && labels.length !== jobs.length) ||
		(failure.iteration &&
			(jobs[failure.iteration.index] !== failure.iteration.id || !labels?.some(Boolean)))
	)
		return
	const container = job.raw_flow?.modules.find((step) => step.id === moduleId)
	if (
		!container ||
		(container.value.type !== 'forloopflow' && container.value.type !== 'whileloopflow')
	)
		return
	return jobs.map((id, i) => {
		const item = values[i]
		const failed = i === failure.iteration?.index || loop.flow_jobs_success?.[i] === false
		let text: string
		let target: RunFailure | undefined
		if (failed) {
			const error = isObject(item) && isObject(item.error) ? item.error.message : undefined
			const leaf = !failure.iteration && id ? iterationLeaf(job, container, item, i) : undefined
			if (leaf && canInspect?.(leaf.id) !== false) {
				target = { ...leaf, iteration: { moduleId, index: i, id, manuallySet: true } }
			}
			text =
				leaf?.message ||
				(i === failure.iteration?.index && failure.message) ||
				(typeof error === 'string' && error) ||
				'Failed'
		} else {
			text = scalarResult(item) ?? 'Completed'
		}
		return { label: labels?.[i] || `Iteration ${i + 1}`, text, failed, target }
	})
}

function iterationLeaf(job: Job, container: FlowModule, item: unknown, index: number) {
	return failedLeaf(
		job,
		container,
		item,
		(part) => part === `loop-${index}` || part === `forloop-${index}`
	)
}

export function runFailure(
	job: Job | undefined,
	states?: Record<string, GraphModuleState>
): RunFailure | undefined {
	if (job?.type !== 'CompletedJob' || job.success !== false || job.canceled) return
	const status = job.flow_status
	const failed = status?.modules?.findLast((module) => module.type === 'Failure')
	const container = job.raw_flow?.modules.find((module) => module.id === failed?.id)
	const error = isObject(job.result) ? job.result.error : undefined
	const index = failed?.flow_jobs_success?.indexOf(false) ?? -1
	const iterationId = failed?.flow_jobs?.[index]
	if (
		failed?.id &&
		iterationId &&
		(container?.value.type === 'forloopflow' || container?.value.type === 'whileloopflow')
	) {
		// Thresholds and early stops return a loop error, even if a single iteration failed.
		if (isObject(error)) {
			return {
				id: failed.id,
				summary: container.summary,
				message: typeof error.message === 'string' ? error.message : undefined
			}
		}
		const failures = failed.flow_jobs_success?.filter((ok) => ok === false).length ?? 0
		if (failures > 1) {
			return { id: failed.id, summary: container.summary, message: `${failures} iterations failed` }
		}
		const result = Array.isArray(job.result) ? job.result[index] : undefined
		const iteration = { id: iterationId, moduleId: failed.id, index, manuallySet: true as const }
		const items = states && iteratorLength(container, job, states)
		const itemLabel =
			failed.flow_jobs_labels?.length === failed.flow_jobs?.length
				? (failed.flow_jobs_labels?.[index] ?? undefined)
				: undefined
		const leaf = iterationLeaf(job, container, result, index)
		if (leaf) {
			const target: RunFailure = { ...leaf, iteration, items, itemLabel }
			if (!states) return target
			let owner = iteration.id
			for (const item of failedInnerItems(target, job, states)) {
				const loop = states[item.moduleId]
				// A different parent's selected item can reuse the same step id.
				if (loop.flow_jobs_owner !== owner) break
				const label =
					loop.flow_jobs_labels?.length === loop.flow_jobs?.length
						? loop.flow_jobs_labels?.[item.index]
						: undefined
				if (label)
					target.innerItemLabel = target.innerItemLabel
						? `${target.innerItemLabel} › ${label}`
						: label
				owner = item.id
			}
			return target
		}
		const itemError = isObject(result) ? result.error : undefined
		// Without a flow_path the error may come from a subflow reusing a step id: accept only a
		// direct child of this loop.
		const child = isObject(itemError)
			? container.value.modules.find(
					(m) => m.id === itemError.step_id && itemError.flow_path == null
				)
			: undefined
		return {
			id: child?.id ?? failed.id,
			summary: child ? child.summary : container.summary,
			iteration,
			items,
			itemLabel,
			message: typeof itemError?.message === 'string' ? itemError.message : undefined
		}
	}

	if (typeof error?.step_id === 'string' && typeof error.job_id === 'string') {
		const step = states?.[error.step_id]
		if (step?.type === 'Failure' && step.job_id === error.job_id)
			return {
				id: error.step_id,
				summary: job.raw_flow && findModuleInFlow(job.raw_flow, error.step_id)?.summary
			}
	}
	if (container?.value.type === 'branchone' || container?.value.type === 'branchall') {
		const kind = container.value.type
		const leaf = failedLeaf(job, container, job.result, (part) =>
			new RegExp(`^${kind}-\\d+$`).test(part)
		)
		if (leaf) return leaf
		const step = states && failedStepInside(container, states)
		if (step) return { id: step.id, summary: step.summary }
	}
	if (failed?.id) return { id: failed.id, summary: container?.summary }
	if (status?.preprocessor_module?.type === 'Failure')
		return { id: 'preprocessor', summary: 'Preprocessor' }
}

// A denied approval fails its branch with an error that names no step. The step states still place
// it, when exactly one step inside failed with no failed step of its own.
function failedStepInside(container: FlowModule, states: Record<string, GraphModuleState>) {
	const failed = collectDescendantFlowModules(container).filter(
		(step) => states[step.id]?.type === 'Failure'
	)
	const leaves = failed.filter(
		(step) => !collectDescendantFlowModules(step).some((inner) => failed.includes(inner))
	)
	return leaves.length === 1 ? leaves[0] : undefined
}

// Only descend through loop and parallel results (arrays). A child flow can reuse an id,
// so the worker path must also place the failure in the current branch or iteration.
function failedLeaf(
	job: Job,
	container: FlowModule,
	result: unknown,
	inStep: (part: string) => boolean
): RunFailure | undefined {
	const root = `${job.script_path || 'tmp/main'}/`
	const steps = new Map(collectDescendantFlowModules(container).map((step) => [step.id, step]))
	const pending: unknown[] = [result]
	let found: (RunFailure & { jobId: string }) | undefined
	while (pending.length) {
		const value = pending.pop()
		if (Array.isArray(value)) {
			for (const item of value) pending.push(item)
			continue
		}
		const error = isObject(value) ? value.error : undefined
		if (!isObject(error) || typeof error.job_id !== 'string' || typeof error.flow_path !== 'string')
			continue
		const step = steps.get(error.step_id)
		if (
			!step ||
			!error.flow_path.startsWith(root) ||
			!inStep(error.flow_path.slice(root.length).split('/')[0])
		)
			continue
		// If multiple branches failed, the payload alone cannot identify which one stopped the run.
		if (found && found.jobId !== error.job_id) return
		found = {
			jobId: error.job_id,
			id: step.id,
			summary: step.summary,
			message: typeof error.message === 'string' ? error.message : undefined
		}
	}
	if (found) return { id: found.id, summary: found.summary, message: found.message }
}

export function restartOf(job: Partial<Job> | undefined): RestartedFrom | undefined {
	return (job?.flow_status as { restarted_from?: RestartedFrom } | undefined)?.restarted_from
}

export function selectedIterationLabel(loop?: GraphModuleState) {
	if (loop?.selectedForloopIndex == null) return
	const index =
		loop.selectedForloopIndex === -1 ? (loop.flow_jobs?.length ?? 0) - 1 : loop.selectedForloopIndex
	if (index < 0) return
	const name = loop.flow_jobs_labels?.[index]
	const label = `Iteration ${index + 1}`
	return {
		index,
		label: name ? `${label} · ${name}` : label,
		short: name ? `#${index + 1} · ${name}` : label
	}
}

/** Once a loop ends, the last child to load need not be the one that failed. */
export function preferredIteration(job: Job | undefined, status: FlowStatusModule) {
	if (!job || !status.id || !status.flow_jobs?.length) return
	if (status.type !== 'Success' && status.type !== 'Failure') return
	const loop = job.raw_flow?.modules.find((step) => step.id === status.id)?.value
	if (loop?.type !== 'forloopflow' && loop?.type !== 'whileloopflow') return
	const failed = status.flow_jobs_success?.indexOf(false) ?? -1
	if (status.type === 'Failure' && failed >= 0) return failed
	const restart = restartOf(job)
	const index = restart?.branch_or_iteration_n
	if (restart?.step_id === status.id && index && !restart.failed_only && status.flow_jobs[index])
		return index
}

// A finished sequential loop only lists jobs it reached. Read the size of a stored list
// when the expression names one directly, without running arbitrary iterator code again.
export function iteratorLength(
	step: FlowModule,
	job: Job,
	states: Record<string, GraphModuleState>
): number | undefined {
	if (step.value.type !== 'forloopflow') return
	const source = step.value.iterator
	if (source.type === 'static') return Array.isArray(source.value) ? source.value.length : undefined
	if (source.type !== 'javascript') return
	const expression = source.expr?.trim() ?? ''
	const nested = /^flow_input\.iter\.value(?:\.([\w$]+))?$/.exec(expression)
	if (nested) {
		const parent = dfsByModule(step.id, job.raw_flow?.modules ?? [])
			.slice(1)
			.find(({ value }) => value.type === 'forloopflow' || value.type === 'whileloopflow')
		const state = parent && states[parent.id]
		if (!state?.selectedForloop || state.selectedForloop !== state.job_id) return
		const item = state.args?.iter?.value
		const list = nested[1] ? item?.[nested[1]] : item
		return Array.isArray(list) ? list.length : undefined
	}
	const match = /^(flow_input|results)\.([\w$]+)$/.exec(expression)
	if (!match) return
	const [, root, id] = match
	if (root === 'results' && states[id]?.flow_jobs) return
	const list = root === 'flow_input' ? job.args?.[id] : states[id]?.result
	if (Array.isArray(list)) return list.length
}

export function iterationCount(
	step: FlowModule | undefined | null,
	state: GraphModuleState | undefined
) {
	const count = state?.flow_jobs?.length ?? 0
	const sequential = step?.value.type !== 'forloopflow' || !step.value.parallel
	if (
		sequential &&
		(state?.type === 'Failure' || (step?.stop_after_if && state?.type === 'Success'))
	)
		return `of ${count} attempted`
	return `of ${state?.iteration_total ?? count}`
}

export function resumedStep(
	job: Partial<Job> | undefined,
	sourceJobs?: string[],
	states?: Record<string, GraphModuleState>
) {
	const restart = restartOf(job)
	const id = restart?.step_id
	const index = restart?.branch_or_iteration_n ?? 0
	if (!job || !id || (!restart.failed_only && index <= 0)) return
	const step = job.raw_flow?.modules?.find((step) => step.id === id)?.value
	if (step?.type !== 'forloopflow' && step?.type !== 'branchall') return
	const unit = step.type === 'forloopflow' ? 'iteration' : 'branch'
	const status = job.flow_status?.modules?.find((step) => step.id === id)
	const jobs = status?.flow_jobs ?? []
	if (restart.failed_only) {
		// Parallel restarts preserve successful jobs in their original, possibly disjoint slots.
		const kept = new Set(
			jobs.filter((child, i) =>
				sourceJobs ? child === sourceJobs[i] : states?.[id]?.childRestarts?.[child]?.kept
			)
		)
		return { id, jobs, unit, kept, parallel: true as const }
	}
	const kept = new Set(jobs.slice(0, index))
	const label =
		step.type === 'branchall' ? step.branches[index]?.summary : status?.flow_jobs_labels?.[index]
	return { id, jobs, unit, kept, parallel: false as const, index, label }
}

export function keptStepIds(
	job: Partial<Job> | undefined,
	states: Record<string, GraphModuleState>,
	resumed = resumedStep(job, undefined, states)
): ReadonlySet<string> {
	const id = restartOf(job)?.step_id
	if (!id) return new Set()
	const modules = job?.raw_flow?.modules ?? []
	const index = modules.findIndex((module) => module.id === id)
	if (index < 0) return new Set()
	const kept = modules.slice(0, index)
	const step = modules[index].value
	function keepBody(body: FlowModule[], child: string | undefined) {
		if (!child || !resumed) return
		if (resumed.kept.has(child)) {
			kept.push(...body)
		} else {
			// A retry at the failed step creates a new child job but reuses its preceding steps.
			const start = states[resumed.id]?.childRestarts?.[child]?.stepId
			if (!start) return
			const index = body.findIndex((module) => module.id === start)
			if (index > 0) kept.push(...body.slice(0, index))
		}
	}
	if (resumed && step.type === 'branchall') {
		step.branches.forEach((branch, i) => keepBody(branch.modules, resumed.jobs[i]))
	} else if (resumed && step.type === 'forloopflow') {
		// All iterations share step ids, so the body's status follows the selected child job.
		keepBody(step.modules, states[id]?.selectedForloop)
	}
	return new Set(collectFlowNodes({ modules: kept }).map(({ module }) => module.id))
}

// Kept jobs have their original timestamps. Including them stretches the timeline across runs.
export function runDurations(
	statuses: Record<string, DurationStatus>,
	kept: ReadonlySet<string>,
	resumed: ReturnType<typeof resumedStep>
) {
	if (!kept.size && !resumed?.kept.size) return statuses
	const durations = { ...statuses }
	for (const id of kept) delete durations[id]
	if (resumed?.kept.size && durations[resumed.id]) {
		const byJob = { ...durations[resumed.id].byJob }
		for (const id of resumed.kept) delete byJob[id]
		durations[resumed.id] = { byJob }
	}
	return durations
}
