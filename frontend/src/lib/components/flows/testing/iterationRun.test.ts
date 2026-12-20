import { expect, it } from 'vitest'
import type { FlowModule, FlowStatusModule, Job } from '$lib/gen'
import {
	groupedFailure,
	groupResultRows,
	iterationForFailure,
	iterationResults,
	iteratorLength,
	runFailure,
	selectedGroupJob
} from './iterationRun'

const script = (id: string, summary?: string) =>
	({
		id,
		summary,
		value: { type: 'rawscript', language: 'bun', content: '', input_transforms: {} }
	}) as FlowModule
const choice = (id: string, modules: FlowModule[]) =>
	({
		id,
		value: { type: 'branchone', default: [script(`${id}-default`)], branches: [{ modules }] }
	}) as unknown as FlowModule
const parallel = (id: string, branches: FlowModule[][]) =>
	({
		id,
		value: { type: 'branchall', parallel: true, branches: branches.map((modules) => ({ modules })) }
	}) as unknown as FlowModule
const loop = (id: string, modules: FlowModule[]) =>
	({
		id,
		summary: 'For each order',
		value: {
			type: 'forloopflow',
			iterator: { type: 'javascript', expr: 'flow_input.orders' },
			modules
		}
	}) as FlowModule

function failedRun(modules: FlowModule[], status: FlowStatusModule, result: unknown): Job {
	return {
		id: 'run',
		type: 'CompletedJob',
		success: false,
		script_path: 'u/admin/orders',
		raw_flow: { modules },
		flow_status: { step: 0, modules: [status], failure_module: { type: 'WaitingForPriorSteps' } },
		result
	} as unknown as Job
}

const failure = (flow_path: string, step_id = 'customs', job_id = 'customs-job') => ({
	error: { name: 'Error', message: 'Postal code is required', step_id, job_id, flow_path }
})

const orders = loop('orders', [
	choice('route', [
		parallel('ship', [[script('pack')], [choice('abroad', [script('customs', 'Prepare customs')])]])
	])
])
const ordersStatus: FlowStatusModule = {
	id: 'orders',
	type: 'Failure',
	flow_jobs: ['i0', 'i1', 'i2'],
	flow_jobs_success: [true, true, false],
	flow_jobs_labels: ['A', 'B', 'ORD-1042']
}

it('opens the failed order within the right batch, even after looking at another order', () => {
	const batch = loop('batch', [orders])
	const batchStatus: FlowStatusModule = {
		id: 'batch',
		type: 'Failure',
		flow_jobs: ['east', 'west'],
		flow_jobs_success: [true, false]
	}
	const job = failedRun([batch], batchStatus, [[], [0, 0, failure('u/admin/orders/loop-1/loop-2')]])
	const target = runFailure(job)!
	const states = {
		batch: { ...batchStatus, args: {}, selectedForloop: 'east' },
		orders: { ...ordersStatus, args: {}, selectedForloop: 'i0', flow_jobs_owner: 'east' }
	}
	expect(runFailure(job, states)?.innerItemLabel).toBeUndefined()
	expect(iterationForFailure(target, job, states)?.id).toBe('west')
	states.batch.selectedForloop = 'west'
	states.orders.flow_jobs_owner = 'west'
	expect(runFailure(job, states)?.innerItemLabel).toBe('ORD-1042')
	expect(iterationForFailure(target, job, states)?.id).toBe('i2')
	states.orders.selectedForloop = 'i2'
	expect(iterationForFailure(target, job, states)).toBeUndefined()
})

it('counts orders in the selected batch only once its own inputs arrive', () => {
	const inner = loop('orders', [])
	if (inner.value.type !== 'forloopflow') throw new Error('Expected a loop')
	inner.value.iterator = { type: 'javascript', expr: 'flow_input.iter.value.orders' }
	const job = failedRun([loop('batch', [inner])], { id: 'batch', type: 'Failure' }, [])
	const batch = {
		args: { iter: { value: { orders: [1, 2, 3, 4] } } },
		selectedForloop: 'west',
		job_id: 'west'
	}
	expect(iteratorLength(inner, job, { batch })).toBe(4)
	batch.selectedForloop = 'east'
	expect(iteratorLength(inner, job, { batch })).toBeUndefined()
})

it('keeps the overall failure separate from the selected iteration, including during a switch', () => {
	const state = {
		...ordersStatus,
		args: {},
		selectedForloop: 'i0',
		job_id: 'i2',
		flow_jobs_duration: { duration_ms: [40, 100, 12] }
	}
	expect(selectedGroupJob(orders, state)?.ready).toBe(false)
	expect(selectedGroupJob(orders, { ...state, job_id: 'i0' })).toMatchObject({
		label: 'Iteration 1 · A',
		type: 'Success',
		ready: true,
		duration: 40
	})
})

it('pairs branch names with the combined result only when the positions agree', () => {
	const step = parallel('both', [[script('hotel')], [script('train')]])
	if (step.value.type !== 'branchall') throw new Error('Expected parallel step')
	step.value.branches[0].summary = 'Hotel'
	step.value.branches[1].summary = 'Train'
	const state = { type: 'Success' as const, args: {}, flow_jobs: ['a', 'b'], job_id: 'b' }
	expect(selectedGroupJob(step, state)?.label).toBe('Branch 2 · Train')
	expect(groupResultRows(step, state, [120, 50])).toEqual([
		{ label: 'Hotel', text: '120', failed: false },
		{ label: 'Train', text: '50', failed: false }
	])
	expect(groupResultRows(step, state, [50])).toBeUndefined()
})

it.each(['loop', 'forloop'])('finds the failed step nested in a %s iteration', (segment) => {
	const path = `u/admin/orders/${segment}-2/branchone-1/branchall-1/branchone-1`
	const job = failedRun([orders], ordersStatus, [
		'Confirmed',
		'Reminder',
		['Packed', failure(path)]
	])
	const failed = runFailure(job)
	const group = { ...ordersStatus, args: {}, flow_jobs_owner: job.id }
	expect(groupResultRows(orders, group, job['result'], job)?.[2]).toEqual({
		label: 'ORD-1042',
		text: 'Postal code is required',
		failed: true
	})
	expect(iterationResults(job, failed)?.[2]).toEqual({
		label: 'ORD-1042',
		text: 'Postal code is required',
		failed: true
	})
	expect(failed).toMatchObject({
		id: 'customs',
		summary: 'Prepare customs',
		message: 'Postal code is required',
		itemLabel: 'ORD-1042',
		iteration: { id: 'i2', moduleId: 'orders', index: 2 }
	})
})

it('keeps aggregate errors and multiple failures on the loop', () => {
	const message = 'Failure threshold reached'
	const threshold = failedRun([orders], ordersStatus, {
		error: { name: 'FailureThresholdReached', message }
	})
	expect(runFailure(threshold)).toMatchObject({ id: 'orders', message })
	expect(runFailure(threshold)?.iteration).toBeUndefined()
	const multiple = failedRun(
		[orders],
		{ ...ordersStatus, flow_jobs_success: [false, true, false] },
		[failure('u/admin/orders/forloop-0'), 'Reminder', failure('u/admin/orders/forloop-2')]
	)
	expect(runFailure(multiple)?.id).toBe('orders')
	expect(runFailure(multiple)?.iteration).toBeUndefined()
	const group = groupedFailure(multiple, runFailure(multiple))
	expect(group?.group).toBe('Iteration')
	expect(group?.target).toBeUndefined()
	expect(group?.iterations?.map((row) => row.target?.iteration?.id)).toEqual([
		'i0',
		undefined,
		'i2'
	])
})

it('stays on the loop when the error is from another iteration or a subflow', () => {
	for (const path of ['u/admin/orders/loop-1/branchone-1', 'f/shared/customs']) {
		const job = failedRun([orders], ordersStatus, ['a', 'b', ['Packed', failure(path)]])
		expect(runFailure(job)).toMatchObject({ id: 'orders', iteration: { index: 2 } })
	}
})

it('stays on the step when several nested steps failed', () => {
	const path = 'u/admin/orders/loop-2/branchone-1/branchall-0'
	const result = ['a', 'b', [failure(path, 'pack', 'pack-job'), failure(`${path}/branchone-1`)]]
	expect(runFailure(failedRun([orders], ordersStatus, result))?.id).toBe('orders')
})

it('names the denied approval inside a branch from the step states', () => {
	const route = choice('route', [script('flag'), script('approve', 'Ask a manager to approve')])
	const status: FlowStatusModule = { id: 'route', type: 'Failure' }
	const denied = { error: { name: 'SuspendedDisapproved', message: 'Disapproved by admin' } }
	const job = failedRun([route], status, denied)
	expect(runFailure(job)?.id).toBe('route')
	const state = (type: string) => ({ type, args: {} })
	const states = { route: state('Failure'), flag: state('Success'), approve: state('Failure') }
	expect(runFailure(job, states)).toMatchObject({
		id: 'approve',
		summary: 'Ask a manager to approve'
	})
})

it('finds the failed step in a top-level parallel branch', () => {
	const ship = parallel('ship', [[script('pack')], [script('customs', 'Prepare customs')]])
	const status: FlowStatusModule = {
		id: 'ship',
		type: 'Failure',
		flow_jobs: ['b0', 'b1'],
		flow_jobs_success: [true, false]
	}
	const result = ['Packed', failure('u/admin/orders/branchall-1')]
	expect(runFailure(failedRun([ship], status, result))).toMatchObject({
		id: 'customs',
		message: 'Postal code is required'
	})
	const subflow = ['Packed', failure('f/shared/customs')]
	expect(runFailure(failedRun([ship], status, subflow))?.id).toBe('ship')
})
