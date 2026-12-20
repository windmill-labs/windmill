import type { FlowModule, FlowStatusModule, Job } from '$lib/gen'
import { expect, it } from 'vitest'
import { flowSketch } from './flowSketch'

const step = (id: string): FlowModule => ({ id, summary: id, value: { type: 'identity' } })
const route: FlowModule = {
	id: 'route',
	value: {
		type: 'branchone',
		branches: [{ expr: 'privateExpression', modules: [step('review')] }],
		default: [step('accept')]
	}
}

function run(modules: FlowStatusModule[], success = true) {
	return {
		type: 'CompletedJob',
		success,
		flow_status: { modules },
		args: { key: 'privateInput' },
		result: 'privateResult'
	} as Job
}

it('records only the chosen arm and never infers child success or retains expressions and payloads', () => {
	const choice = (branch_chosen?: FlowStatusModule['branch_chosen']) =>
		flowSketch([route], run([{ id: 'route', type: 'Success', branch_chosen }]))
	const preview = choice({ type: 'branch', branch: 0 })
	expect(preview.steps[0].branches?.map((arm) => arm.taken)).toEqual([true, false])
	expect(preview.steps[0].branches?.[0].steps[0].mark).toBeUndefined()
	expect(JSON.stringify(preview)).not.toContain('private')
	expect(choice({ type: 'default' }).steps[0].branches?.map((arm) => arm.taken)).toEqual([
		false,
		true
	])
	expect(choice({ type: 'branch' }).steps[0].branches?.map((arm) => arm.taken)).toEqual([
		undefined,
		undefined
	])
})

it('keeps waiting work distinct from an active agent', () => {
	const job = {
		type: 'QueuedJob',
		running: true,
		flow_status: {
			step: 0,
			modules: [
				{
					id: 'agent',
					type: 'InProgress',
					job: 'current',
					agent_actions: [{ type: 'question', question: 'private' }]
				}
			]
		}
	} as Job
	const sketch = flowSketch([step('agent')], job)
	expect(sketch.outcome).toBe('Waiting')
	expect(sketch.steps[0].mark).toBe('waiting')
	expect(JSON.stringify(sketch)).not.toContain('private')
})

it('does not imply a canceled run is waiting or ran every allocated iteration', () => {
	const loop: FlowModule = {
		id: 'check',
		value: {
			type: 'forloopflow',
			parallel: true,
			iterator: { type: 'static', value: [1, 2] },
			modules: [step('validate')]
		}
	}
	const job = run(
		[
			{ id: 'check', type: 'InProgress', flow_jobs: ['a', 'b'] },
			{ id: 'request', type: 'WaitingForEvents' }
		],
		false
	)
	const sketch = flowSketch([loop, step('request')], { ...job, canceled: true } as Job)
	expect(sketch.outcome).toBe('Canceled')
	expect(sketch.steps[0].detail).toBe('2 iterations scheduled')
	expect(sketch.steps[1].mark).toBeUndefined()
})

it('names the failed script even when only its parent has a summary', () => {
	const child: FlowModule = {
		id: 'review',
		value: { type: 'script', path: 'f/expense/check_budget', input_transforms: {} }
	}
	const modules: FlowModule[] = [
		{ ...route, summary: 'Decide', value: { type: 'branchone', branches: [], default: [child] } }
	]
	const job = {
		...run([{ id: 'route', type: 'Failure' }], false),
		raw_flow: { modules },
		result: { error: { job_id: 'failed', step_id: child.id, flow_path: 'tmp/main/branchone-0' } }
	} as Job
	expect(flowSketch(modules, job).failure).toBe('check_budget')
})

it('only labels ordinary continuation after a choice in the plan', () => {
	const next = step('issue')
	expect(flowSketch([route, next]).steps[0].onSuccess).toBe(true)
	expect(flowSketch([route, next], run([])).steps[0].onSuccess).toBeUndefined()
	expect(
		flowSketch([{ ...route, continue_on_error: true }, next]).steps[0].onSuccess
	).toBeUndefined()
	expect(flowSketch([route]).steps[0].onSuccess).toBeUndefined()
})

it('keeps the failed step visible in a long run and distinguishes explicit skips from unstarted work', () => {
	const steps = Array.from({ length: 15 }, (_, i) => step(`s${i}`))
	const preview = flowSketch(
		steps,
		run(
			[
				{ id: 's0', type: 'Success', skipped: true },
				{ id: 's8', type: 'Failure' },
				{ id: 's14', type: 'WaitingForPriorSteps' }
			],
			false
		)
	)
	expect(preview.steps.map((step) => step.mark)).toEqual([
		'skipped',
		undefined,
		'failed',
		undefined,
		'unstarted'
	])
	expect(preview.failure).toBe('s8')
})

it('hides the worker’s pause boundary but keeps a real step with a similar id', () => {
	const virtual = {
		...step('approve-v'),
		summary: 'Virtual module needed for suspend/sleep when last module'
	}
	const preview = flowSketch([
		{ ...step('approve'), suspend: { required_events: 1 } },
		virtual,
		step('real-v')
	])
	expect(preview.count).toBe(2)
	expect(preview.steps.map((node) => node.title)).toEqual(['approve', 'real-v'])
})
