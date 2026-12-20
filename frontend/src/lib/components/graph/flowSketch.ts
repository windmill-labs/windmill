import type { FlowModule, FlowStatusModule, Job } from '$lib/gen'
import { isSuspended, waitingRequest } from '../agentRequest'
import { runFailure } from '../flows/testing/iterationRun'
import { findModuleInFlow, getChildModuleBranches, isAuthoredStep } from '../flows/flowTree'

export type StepMark = 'completed' | 'failed' | 'active' | 'skipped' | 'unstarted' | 'waiting'
type Kind = 'step' | 'choice' | 'parallel' | 'sequence' | 'pause' | 'loop' | 'more'
type Branch = { name: string; taken?: boolean; steps: SketchStep[] }
export type SketchStep = {
	title: string
	kind: Kind
	mark?: StepMark
	detail?: string
	branches?: Branch[]
	onSuccess?: boolean
}

export type FlowSketch = {
	steps: SketchStep[]
	count: number
	failure?: string
	outcome?: string
}

function stepKind({ value, suspend }: FlowModule): Kind {
	switch (value.type) {
		case 'branchone':
			return 'choice'
		case 'branchall':
			return value.parallel === false ? 'sequence' : 'parallel'
		case 'forloopflow':
		case 'whileloopflow':
			return 'loop'
		default:
			return suspend ? 'pause' : 'step'
	}
}

function stepTitle({ summary, value }: FlowModule) {
	if (summary?.trim()) return summary.trim()
	switch (value.type) {
		case 'forloopflow':
			return 'For each item'
		case 'whileloopflow':
			return 'While loop'
		case 'branchone':
			return 'Choose a path'
		case 'aidecision':
			return 'AI decision'
		case 'branchall':
			return value.parallel === false ? 'Run in order' : 'Run in parallel'
		case 'aiagent':
			return 'AI agent'
		case 'flow':
		case 'script':
			return value.path.split('/').pop() || 'Run step'
		case 'rawscript':
			return 'Run code'
		default:
			return 'Step'
	}
}

export function stepMark(status?: FlowStatusModule, job?: Job): StepMark | undefined {
	if (!job || !status) return
	if (status.skipped) return 'skipped'
	switch (status.type) {
		case 'Success':
			return 'completed'
		case 'Failure':
			return job.type === 'CompletedJob' && job.canceled ? undefined : 'failed'
		case 'WaitingForEvents':
			return job.type === 'QueuedJob' ? 'waiting' : undefined
		case 'WaitingForPriorSteps':
			return job.type === 'CompletedJob' ? 'unstarted' : undefined
		case 'InProgress':
			if (job.type === 'QueuedJob') return waitingRequest(status) ? 'waiting' : 'active'
			return
	}
}

// A small picture still needs the beginning, the end and the step that needs attention.
function visibleSteps(steps: SketchStep[], limit: number) {
	if (steps.length <= limit) return steps
	const attention = steps.findIndex(
		(step) => step.mark === 'failed' || step.mark === 'waiting' || step.mark === 'active'
	)
	const more = (n: number): SketchStep => ({
		title: `${n} more ${n === 1 ? 'step' : 'steps'}`,
		kind: 'more'
	})
	if (attention > 1 && attention < steps.length - 2 && limit >= 5) {
		return [
			steps[0],
			more(attention - 1),
			steps[attention],
			more(steps.length - attention - 2),
			steps[steps.length - 1]
		]
	}
	const end = attention === steps.length - 2 ? 2 : 1
	return [...steps.slice(0, limit - end - 1), more(steps.length - limit + 1), ...steps.slice(-end)]
}

function stepCount(steps: FlowModule[]): number {
	return steps.reduce((total, step) => {
		if (!isAuthoredStep(step)) return total
		return (
			total + 1 + getChildModuleBranches(step).reduce((n, children) => n + stepCount(children), 0)
		)
	}, 0)
}

function sketchStep(step: FlowModule): SketchStep {
	return { title: stepTitle(step), kind: stepKind(step) }
}

// A parent's success doesn't prove that a particular child ran. Only record a
// route from the job's decision, with the original branch order and default.
function sketchBranches(step: FlowModule, status?: FlowStatusModule): Branch[] | undefined {
	const { value } = step
	if (value.type !== 'branchone' && value.type !== 'branchall') return
	if (value.type === 'branchall' && value.parallel === false) return
	const decision =
		value.type === 'branchone' && !status?.skipped ? status?.branch_chosen : undefined
	const chosen =
		decision?.type === 'default' ||
		(decision?.branch !== undefined && value.branches[decision.branch])
			? decision
			: undefined
	const arms: Branch[] = value.branches.map<Branch>((branch, index) => ({
		name:
			branch.summary?.trim() ||
			(value.type === 'branchone' ? `Path ${index + 1}` : `Branch ${index + 1}`),
		taken: chosen ? chosen.type !== 'default' && chosen.branch === index : undefined,
		steps: visibleSteps(branch.modules.filter(isAuthoredStep).map(sketchStep), 3)
	}))
	if (value.type === 'branchone') {
		arms.push({
			name: 'Otherwise',
			taken: chosen ? chosen.type === 'default' : undefined,
			steps: visibleSteps(value.default.filter(isAuthoredStep).map(sketchStep), 3)
		})
	}
	return arms
}

function ordinaryStep(step: FlowModule) {
	return !step.continue_on_error && !step.stop_after_if && !step.skip_if && !step.mock?.enabled
}

function outcome(job?: Job) {
	if (!job) return
	if (job.type === 'CompletedJob') {
		if (job.is_skipped) return 'Skipped'
		return job.canceled ? 'Canceled' : job.success ? 'Succeeded' : 'Failed'
	}
	if (job.type === 'QueuedJob') {
		if (isSuspended(job)) return 'Waiting'
		return job.running ? 'Running' : 'Queued'
	}
}

export function flowSketch(modules: FlowModule[], job?: Job): FlowSketch {
	const states = new Map(job?.flow_status?.modules?.map((status) => [status.id, status]))
	const visible = modules.filter(isAuthoredStep)
	let room = 7 - visible.length
	const steps = visible.map((step, index) => {
		const status = states.get(step.id)
		const node = sketchStep(step)
		node.mark = stepMark(status, job)
		const lanes = getChildModuleBranches(step)
		if (node.kind === 'loop') {
			if (status?.flow_jobs && !status.skipped) {
				const count = status.flow_jobs.length
				// Parallel loops allocate jobs before any worker picks them up.
				const scheduled =
					count > 0 &&
					status.type !== 'Success' &&
					status.flow_jobs_duration?.started_at?.filter(Boolean).length !== count
				node.detail = `${count} ${count === 1 ? 'iteration' : 'iterations'}${scheduled ? ' scheduled' : ''}`
			} else {
				const inside = stepCount(lanes[0])
				node.detail = `${inside} ${inside === 1 ? 'step' : 'steps'} inside`
			}
		} else if (node.kind === 'choice' || node.kind === 'parallel') {
			const arms = sketchBranches(step, status)
			if (!arms) return node
			const height = Math.max(1, ...arms.map((b) => b.steps.length))
			if (arms.length >= 2 && arms.length <= 3 && height <= room) {
				node.branches = arms
				const next = visible[index + 1]
				if (
					!job &&
					node.kind === 'choice' &&
					next &&
					!next.skip_if &&
					ordinaryStep(step) &&
					lanes.every((lane) =>
						lane.every((child) => getChildModuleBranches(child).length === 0 && ordinaryStep(child))
					)
				)
					node.onSuccess = true
				room -= height
			} else {
				node.detail = arms.find((arm) => arm.taken)?.name ?? `${arms.length} paths`
			}
		}
		return node
	})
	const failure = runFailure(job)
	const failedModule =
		failure && !failure.summary?.trim() && findModuleInFlow({ modules }, failure.id)
	const failedStep =
		failure?.summary?.trim() ||
		(failedModule
			? stepTitle(failedModule)
			: steps.findLast((step) => step.mark === 'failed')?.title)
	return {
		steps: visibleSteps(steps, 6),
		count: stepCount(visible),
		outcome: outcome(job),
		failure:
			failure && failedStep
				? failedStep + (failure.iteration ? ` · Iteration ${failure.iteration.index + 1}` : '')
				: undefined
	}
}
