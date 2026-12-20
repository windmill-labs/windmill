import { deepEqual } from 'fast-equals'
import type { FlowModule, Job, RestartedFrom } from '$lib/gen'
import type { GraphModuleState } from '$lib/components/graph'
import { dfs } from '../dfs'
import { collectDescendantFlowModules, findModuleInModules } from '../flowTree'
import { iteratorLength } from './iterationRun'
import { throughStep } from './throughStep'

/** A row of the menu that starts a run at a step of the run on screen. */
export type FromStepRow = {
	label: string
	/** What the run does, or why it cannot start. */
	description: string
	disabled: boolean
	/** Where the run starts. Absent on a row that cannot start one. */
	restartedFrom?: RestartedFrom
	choose?: {
		unit: 'iteration' | 'branch'
		count: number
		labels?: (string | null | undefined)[]
		items?: number
	}
}

export type FromStepContext = {
	/** The run on screen. */
	job: Job | undefined
	/** The flow being edited. */
	flow: { value: { modules: FlowModule[] } }
	stepId: string
	/** A restart of a partial test ends at the same step. */
	through?: string
	/** A run started from the editor is in flight. */
	isRunning: boolean
	/** The name of the run on screen. */
	runLabel: string
	/** The per-step states of the run on screen. */
	moduleStates: Record<string, GraphModuleState>
}

const CONTAINERS = ['forloopflow', 'whileloopflow', 'branchone', 'branchall']

// The loop or branch step of the top level that holds the step. A tool of an agent is not
// inside one, and neither are the preprocessor and the error handler.
function topLevelContainerOf(modules: FlowModule[], stepId: string): FlowModule | undefined {
	return modules.find(
		(module) =>
			CONTAINERS.includes(module.value.type) &&
			collectDescendantFlowModules(module).some((inner) => inner.id === stepId)
	)
}

// The server runs a loop in sequence unless told otherwise, and branches in parallel unless
// told otherwise.
function runsInParallel(module: FlowModule): boolean {
	const value = module.value
	return (
		(value.type === 'forloopflow' && value.parallel === true) ||
		(value.type === 'branchall' && value.parallel !== false)
	)
}

function canReuseChildren(step: FlowModule, ran: FlowModule): boolean {
	if (runsInParallel(step) !== runsInParallel(ran)) return false
	if (step.value.type === 'forloopflow' && ran.value.type === 'forloopflow')
		return deepEqual(step.value.iterator, ran.value.iterator)
	return step.value.type === 'branchall' && ran.value.type === 'branchall'
}

// A restart inherits the original status slots by position, even after the restart step.
// A shorter preview can also have stopped inside a branch or loop. Compare the scoped
// structure, leaving code and inputs editable.
export function matchesRestartScope(
	job: Job | undefined,
	modules: FlowModule[],
	restart?: RestartedFrom
) {
	const ran = job?.raw_flow?.modules
	const slots = job?.flow_status?.modules
	if (job?.type !== 'CompletedJob' || !ran || !slots) return false
	const last = modules.at(-1)
	if (last?.sleep || last?.suspend) {
		modules = [...modules, { id: `${last.id}-v`, value: { type: 'identity' } }]
	}
	if (slots.length !== modules.length || modules.some((m, i) => slots[i].id !== m.id)) return false
	const structure = (steps: FlowModule[]) =>
		dfs(steps, (m, _, branches) => [m.id, m.value.type, ...branches.map((b) => b.length)], {
			skipToolNodes: true
		})
	if (!deepEqual(structure(modules), structure(ran))) return false
	if (restart) {
		const i = modules.findIndex((m) => m.id === restart.step_id)
		if (i < 0) return false
		if (restart.failed_only || restart.branch_or_iteration_n)
			return canReuseChildren(modules[i], ran[i])
	}
	return true
}

function plural(count: number, one: string, many: string): string {
	return count === 1 ? one : many
}

function keepIterations(start: number): string {
	return start === 1 ? '' : start === 2 ? 'Keep iteration 1. ' : `Keep iterations 1–${start - 1}. `
}

export function restartIterations(start: number, items: number | undefined): string {
	const keep = keepIterations(start)
	if (items != null && items >= start) return `${keep}Continue from item ${start} of ${items}.`
	return `${keep}Run item ${start} and any remaining items.`
}

function failedIterationRow(
	context: FromStepContext,
	container: FlowModule,
	end: string
): FromStepRow | undefined {
	const { job, moduleStates, stepId } = context
	const loop = moduleStates[container.id]
	if (!job || job.canceled || loop?.type !== 'Failure' || moduleStates[stepId]?.type !== 'Failure')
		return

	// A positional restart would repeat later successes or name the wrong item after an
	// iterator edit. Only offer the loop's own restart for a failure that stopped the loop.
	const last = (loop.flow_jobs?.length ?? 0) - 1
	if (
		last < 1 ||
		loop.flow_jobs_success?.[last] !== false ||
		(loop.selectedForloopIndex !== last && loop.selectedForloopIndex !== -1)
	)
		return
	if (container.value.type !== 'forloopflow') return

	const retry = fromStepRows({ ...context, stepId: container.id }).find(
		(row) => !row.choose && row.restartedFrom?.branch_or_iteration_n === last
	)
	if (!retry) return
	const name = loop.flow_jobs_labels?.[last]
	const n = last + 1
	const items = iteratorLength(container, job, moduleStates)
	const item = items != null && items >= n ? `item ${n} of ${items}` : `item ${n}`
	return {
		...retry,
		label: name ? `Restart ${name} (item ${n})` : `Restart item ${n}`,
		description: `${keepIterations(n)}Repeat ${item} from the start, including successful steps. Continue ${end}.`
	}
}

/**
 * The rows of "From step x to the end" for a step: none where a run cannot start (the first
 * step, where it would be the whole flow, a tool of an agent, the preprocessor, the error
 * handler), else one row, disabled with its reason as description when the run on screen cannot
 * be continued from there. A loop or a "run all branches" step in which something did not
 * succeed can also keep earlier results or retry just the failures.
 *
 * The refusals repeat the server's rules, which it applies to the run on screen: every step
 * before the start must have succeeded in it, and only a step of the top level can be started at.
 */
export function fromStepRows(context: FromStepContext): FromStepRow[] {
	const { job, flow, stepId, through, isRunning, runLabel, moduleStates } = context
	const modules = flow.value.modules
	const index = modules.findIndex((module) => module.id === stepId)
	const container = index === -1 ? topLevelContainerOf(modules, stepId) : undefined
	if (index === -1 && !container) return []

	function stepName(id: string, noun = 'step') {
		const summary = findModuleInModules(modules, id)?.summary?.trim()
		return summary ? `“${summary}”` : `${noun} ${id}`
	}
	const end = through ? `through ${stepName(through)}` : 'to the end'
	const startName = stepName(stepId)
	const label = through === stepId ? `Restart ${startName}` : `From ${startName} ${end}`
	const refused = (description: string): FromStepRow[] =>
		index === 0 ? [] : [{ label, description, disabled: true }]

	if (isRunning) return refused('A run is in progress. Wait for it to end, or cancel it.')
	if (!job) return refused('Needs a finished run to start from. Test the flow first.')
	if (job.type !== 'CompletedJob') return refused(`Run ${runLabel} has not finished.`)
	if (container) {
		const retry = failedIterationRow(context, container, end)
		if (retry) return [retry]
		return refused(
			container.value.type === 'forloopflow' || container.value.type === 'whileloopflow'
				? `Open ${stepName(container.id, 'loop')} and use the arrow next to “Test an iteration” to see its test options.`
				: `To restart this branch, open ${stepName(container.id)} and check its test options.`
		)
	}

	const ran = job.raw_flow?.modules ?? []
	const before = modules.slice(0, index).map((module) => module.id)
	const sameStepsUpToHere = [...before, stepId].every((id, i) => ran[i]?.id === id)
	if (!sameStepsUpToHere) {
		return refused(
			`The steps before ${startName} differ from run ${runLabel}. Test the flow first.`
		)
	}

	const statuses = job.flow_status?.modules ?? []
	const notSucceeded = before.find(
		(id) => statuses.find((status) => status.id === id)?.type !== 'Success'
	)
	if (notSucceeded) {
		const fix = notSucceeded === before[0] ? 'Test the flow.' : `Start from step ${notSucceeded}.`
		return refused(`Step ${notSucceeded}, before it, did not succeed in run ${runLabel}. ${fix}`)
	}

	const scoped = through ? throughStep(flow.value, through)?.value.modules : modules
	if (!scoped || !matchesRestartScope(job, scoped)) {
		return refused(`Run ${runLabel} used different steps. Test the flow before restarting.`)
	}

	const step = modules[index]
	const type = step.value.type
	const items = iteratorLength(step, job, moduleStates)
	const from = (
		at: Pick<RestartedFrom, 'branch_or_iteration_n' | 'failed_only' | 'from_failed_step'>
	) => ({
		flow_job_id: job.id,
		step_id: stepId,
		...at
	})

	const rows: FromStepRow[] = []
	if (index > 0) {
		const again =
			type === 'forloopflow' || type === 'whileloopflow'
				? ` Start at item 1${items ? ` of ${items}` : ''}.`
				: type === 'branchall'
					? ' Every branch runs again.'
					: ''
		rows.push({
			label,
			description: `Reuse the inputs and earlier results from run ${runLabel}.${again}`,
			disabled: false,
			restartedFrom: from({ branch_or_iteration_n: 0 })
		})
	}

	// The server keeps child jobs by position in the original run.
	const ranStep = ran[index]
	if (!canReuseChildren(step, ranStep)) return rows
	const status = statuses.find((entry) => entry.id === stepId)
	const succeeded = status?.flow_jobs_success ?? moduleStates[stepId]?.flow_jobs_success ?? []
	const total = (status?.flow_jobs ?? moduleStates[stepId]?.flow_jobs)?.length ?? 0
	const outcomes = Array.from({ length: total }, (_, i) => succeeded[i] === true)
	const failed = outcomes.filter((ok) => !ok).length
	const unit = type === 'forloopflow' ? 'iteration' : 'branch'
	const units = type === 'forloopflow' ? 'iterations' : 'branches'

	if (runsInParallel(ranStep)) {
		if (!failed) return rows
		if (failed < total) {
			rows.push({
				label: `${label}, failed ${units} only`,
				description: `${plural(failed, `The failed ${unit} runs`, `The ${failed} failed ${units} run`)} from the start. The others keep their results.`,
				disabled: false,
				restartedFrom: from({ branch_or_iteration_n: 0, failed_only: true })
			})
		}
		const hasEarlierSteps =
			ranStep.value.type === 'forloopflow'
				? ranStep.value.modules.length > 1
				: ranStep.value.type === 'branchall' &&
					ranStep.value.branches.some((branch, i) => !outcomes[i] && branch.modules.length > 1)
		if (hasEarlierSteps) {
			rows.push({
				label: 'Resume at each failed step',
				description: `Keep completed steps inside failed ${units} and all successful ${units}. Continue ${end}.`,
				disabled: false,
				restartedFrom: from({ branch_or_iteration_n: 0, failed_only: true, from_failed_step: true })
			})
		}
		return rows
	}

	const first = outcomes.indexOf(false)
	const labels =
		step.value.type === 'branchall'
			? step.value.branches.map((branch) => branch.summary)
			: (status?.flow_jobs_labels ?? moduleStates[stepId]?.flow_jobs_labels)
	if (first > 0) {
		const name = labels?.[first]
		const startsAt =
			name && unit === 'iteration'
				? `iteration ${first + 1} (${name})`
				: `${unit} ${name ? `"${name}"` : first + 1}${through === stepId ? '' : ` of ${startName}`}`
		const kept =
			unit === 'iteration'
				? restartIterations(first + 1, items)
				: plural(
						first,
						'The branch before it keeps its result.',
						'The branches before it keep their results.'
					)
		rows.push({
			label: `From ${startsAt} ${end}`,
			description: kept,
			disabled: false,
			restartedFrom: from({ branch_or_iteration_n: first })
		})
	}
	// With only two jobs and a failure on the second, both starting points already have a row.
	if (total > 1 && !(total === 2 && first === 1)) {
		const selected = moduleStates[stepId]?.selectedForloopIndex
		const start =
			selected != null && selected >= 0 && selected < total ? selected : Math.max(first, 0)
		rows.push({
			label: unit === 'iteration' ? 'Choose an iteration…' : 'Choose a branch…',
			description: `Keep earlier results and continue from the selected ${unit} ${end}.`,
			disabled: false,
			restartedFrom: from({ branch_or_iteration_n: start }),
			choose: { unit, count: total, labels, items }
		})
	}
	return rows
}
