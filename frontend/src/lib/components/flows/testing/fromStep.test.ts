import { describe, expect, it } from 'vitest'
import type { FlowModule, FlowStatusModule, Job } from '$lib/gen'
import { fromStepRows, type FromStepContext } from './fromStep'
import {
	keptStepIds,
	preferredIteration,
	resumedStep,
	runDurations,
	runFailure
} from './iterationRun'

function script(id: string): FlowModule {
	return {
		id,
		value: { type: 'rawscript', language: 'bun', content: '', input_transforms: {} }
	} as FlowModule
}

function loop(id: string, modules: FlowModule[], parallel = false): FlowModule {
	return {
		id,
		value: {
			type: 'forloopflow',
			iterator: { type: 'javascript', expr: '[1, 2, 3]' },
			skip_failures: true,
			parallel,
			modules
		}
	} as FlowModule
}

function allBranches(id: string, summaries: string[], parallel: boolean): FlowModule {
	return {
		id,
		value: {
			type: 'branchall',
			parallel,
			branches: summaries.map((summary, i) => ({ summary, modules: [script(`${id}${i}`)] }))
		}
	} as FlowModule
}

function agent(id: string, tools: FlowModule[]): FlowModule {
	return { id, value: { type: 'aiagent', input_transforms: {}, tools } } as unknown as FlowModule
}

const ok = (id: string): FlowStatusModule => ({ id, type: 'Success' })

/** A step with several jobs, one per iteration or branch, and whether each succeeded. */
function many(id: string, succeeded: boolean[]): FlowStatusModule {
	return {
		id,
		type: succeeded.every(Boolean) ? 'Success' : 'Failure',
		flow_jobs: succeeded.map((_, i) => `${id}-job-${i}`),
		flow_jobs_success: succeeded
	}
}

function run(modules: FlowModule[], statuses: FlowStatusModule[], finished = true): Job {
	return {
		id: 'run-1',
		type: finished ? 'CompletedJob' : 'QueuedJob',
		raw_flow: { modules },
		flow_status: { step: 0, modules: statuses, failure_module: { type: 'WaitingForPriorSteps' } }
	} as unknown as Job
}

function rows(modules: FlowModule[], stepId: string, context: Partial<FromStepContext> = {}) {
	return fromStepRows({
		job: undefined,
		flow: { value: { modules } },
		stepId,
		isRunning: false,
		runLabel: '12:04:31',
		moduleStates: {},
		...context
	})
}

it('locates the failed item using the run’s own loop body', () => {
	const batch = loop('batch', [{ ...script('check'), summary: 'Check amount' }])
	const job = run([batch, script('send')], [many('batch', [true, false])])
	if (job.type !== 'CompletedJob') throw new Error('Expected a completed run')
	job.success = false
	job.result = [1, { error: { step_id: 'check' } }]
	expect(runFailure(job)).toMatchObject({
		id: 'check',
		summary: 'Check amount',
		iteration: { id: 'batch-job-1', index: 1 }
	})
	job.result = [1, { error: { step_id: 'send' } }]
	expect(runFailure(job)?.id).toBe('batch')
})

it('marks steps inside a resumed loop as kept only when viewing an earlier iteration', () => {
	const job = run([script('a'), loop('h', [script('i')])], [ok('a'), many('h', [true, true])])
	const restarted_from = { step_id: 'h', branch_or_iteration_n: 1 }
	const retry = { ...job, flow_status: { ...job.flow_status!, restarted_from } }
	const kept = (selectedForloop: string) =>
		keptStepIds(retry, { h: { type: 'Success', args: {}, selectedForloop } })
	expect(kept('h-job-0')).toEqual(new Set(['a', 'i']))
	expect(kept('h-job-1')).toEqual(new Set(['a']))
})

it('marks only the unchanged jobs of a parallel retry as kept', () => {
	const job = run([loop('h', [script('i')], true)], [many('h', [true, true, true])])
	const retry = {
		...job,
		flow_status: { ...job.flow_status!, restarted_from: { step_id: 'h', failed_only: true } }
	}
	expect(resumedStep(retry)?.kept.size).toBe(0)
	expect(resumedStep(retry, ['h-job-0', 'old', 'h-job-2'])?.kept).toEqual(
		new Set(['h-job-0', 'h-job-2'])
	)
})

it('keeps linked parallel branches and the prefix of a resumed branch out of retry timings', () => {
	const batch = allBranches('b', ['One', 'Two', 'Three'], true)
	if (batch.value.type !== 'branchall') throw new Error('Expected branches')
	batch.value.branches[1].modules.unshift(script('prepare'))
	batch.value.branches[2].modules.push(loop('loop', [script('nested')]))
	const job = run([batch], [many('b', [true, true, true])])
	const restarted_from = { step_id: 'b', failed_only: true, from_failed_step: true }
	const retry = { ...job, flow_status: { ...job.flow_status!, restarted_from } }
	const resumed = resumedStep(retry, ['b-job-0', 'failed', 'b-job-2'])
	const states = {
		b: {
			type: 'Success' as const,
			args: {},
			childRestarts: { 'b-job-1': { kept: false, stepId: 'b1' } }
		}
	}
	const kept = keptStepIds(retry, states, resumed)
	expect(kept).toEqual(new Set(['b0', 'prepare', 'b2', 'loop', 'nested']))
	const b = { byJob: { 'b-job-0': {}, 'b-job-1': {}, 'b-job-2': {} } }
	expect(runDurations({ b, nested: { byJob: {} } }, kept, resumed)).toEqual({
		b: { byJob: { 'b-job-1': {} } }
	})
})

describe('fromStepRows', () => {
	const steps = [script('a'), script('b'), script('c')]
	const finished = run(steps, [ok('a'), ok('b'), ok('c')])

	it('starts a run at a step that is not the first one', () => {
		expect(rows(steps, 'c', { job: finished })).toEqual([
			{
				label: 'From step c to the end',
				description: 'Reuse the inputs and earlier results from run 12:04:31.',
				disabled: false,
				restartedFrom: { flow_job_id: 'run-1', step_id: 'c', branch_or_iteration_n: 0 }
			}
		])
	})

	it('requires the scoped draft, run definition and inherited status slots to agree through the end', () => {
		const prefix = steps.slice(0, 2)
		const partial = run(prefix, [ok('a'), ok('b')])
		expect(rows(steps, 'b', { job: partial, through: 'b' })[0].disabled).toBe(false)
		expect(rows(steps, 'b', { job: partial })[0].disabled).toBe(true)
		const edited = [...prefix, script('added'), steps[2]]
		expect(rows(edited, 'b', { job: finished })[0].disabled).toBe(true)
		expect(rows(steps, 'b', { job: run(steps, [ok('a'), ok('b')]) })[0].disabled).toBe(true)
	})

	it('keeps a partial loop bounded and refuses to reuse iteration positions after an iterator edit', () => {
		const flow = [script('a'), loop('h', [script('i'), script('send')])]
		const job = run([script('a'), loop('h', [script('i')])], [ok('a'), many('h', [true, false])])
		expect(rows(flow, 'h', { job })[0].disabled).toBe(true)
		expect(rows(flow, 'h', { job, through: 'i' })).toHaveLength(2)
		if (flow[1].value.type === 'forloopflow')
			flow[1].value.iterator = { type: 'javascript', expr: '[3, 2, 1]' }
		expect(rows(flow, 'h', { job, through: 'i' })).toMatchObject([
			{ restartedFrom: { branch_or_iteration_n: 0 } }
		])
	})

	it('counts the server slot after a final sleep', () => {
		const flow = [script('a'), { ...script('b'), sleep: { type: 'static' as const, value: 1 } }]
		const job = run(
			[...flow, { id: 'b-v', value: { type: 'identity' } }],
			[ok('a'), ok('b'), ok('b-v')]
		)
		expect(rows(flow, 'b', { job })[0].disabled).toBe(false)
		expect(rows([script('a'), script('b')], 'b', { job })[0].disabled).toBe(true)
	})

	it('has no row where a run cannot start', () => {
		const flow = [script('a'), agent('b', [script('tool')])]
		const job = run(flow, [ok('a'), ok('b')])
		expect(rows(flow, 'a', { job })).toEqual([])
		expect(rows(flow, 'a')).toEqual([])
		expect(rows(flow, 'tool', { job })).toEqual([])
		expect(rows(flow, 'preprocessor', { job })).toEqual([])
		expect(rows(flow, 'failure', { job })).toEqual([])
	})

	it('gives the first refusal that applies as the reason of a disabled row', () => {
		const reason = (stepId: string, context: Partial<FromStepContext>, flow = steps) => {
			const [row, ...others] = rows(flow, stepId, context)
			expect(others).toEqual([])
			expect(row).toMatchObject({ label: `From step ${stepId} to the end`, disabled: true })
			expect(row.restartedFrom).toBeUndefined()
			return row.description
		}
		const nested = [script('a'), loop('h', [script('i')])]

		expect(reason('c', { job: finished, isRunning: true })).toBe(
			'A run is in progress. Wait for it to end, or cancel it.'
		)
		expect(reason('c', {})).toBe('Needs a finished run to start from. Test the flow first.')
		expect(reason('c', { job: run(steps, [ok('a')], false) })).toBe(
			'Run 12:04:31 has not finished.'
		)
		expect(reason('i', { job: run(nested, [ok('a'), ok('h')]) }, nested)).toBe(
			'Open loop h and use the arrow next to “Test an iteration” to see its test options.'
		)
		// Reordered, and absent from the run.
		const reordered = run([script('b'), script('a'), script('c')], [ok('b'), ok('a'), ok('c')])
		const shorter = run([script('a'), script('b')], [ok('a'), ok('b')])
		for (const job of [reordered, shorter]) {
			expect(reason('c', { job })).toBe(
				'The steps before step c differ from run 12:04:31. Test the flow first.'
			)
		}
		expect(reason('c', { job: run(steps, [ok('a'), { id: 'b', type: 'Failure' }]) })).toBe(
			'Step b, before it, did not succeed in run 12:04:31. Start from step b.'
		)
		expect(reason('c', { job: run(steps, [{ id: 'a', type: 'Failure' }]) })).toBe(
			'Step a, before it, did not succeed in run 12:04:31. Test the flow.'
		)
	})

	it('offers a loop run in sequence from its first iteration that did not succeed', () => {
		const flow = [script('a'), loop('h', [script('i')])]
		const job = run(flow, [ok('a'), many('h', [true, true, false])])
		expect(rows(flow, 'h', { job })).toMatchObject([
			{
				label: 'From step h to the end',
				description: expect.stringMatching(/Start at item 1\.$/),
				restartedFrom: { flow_job_id: 'run-1', step_id: 'h', branch_or_iteration_n: 0 }
			},
			{
				label: 'From iteration 3 of step h to the end',
				description: 'Keep iterations 1–2. Run item 3 and any remaining items.',
				disabled: false,
				restartedFrom: { flow_job_id: 'run-1', step_id: 'h', branch_or_iteration_n: 2 }
			},
			{ choose: { unit: 'iteration', count: 3 } }
		])
		const allGood = run(flow, [ok('a'), many('h', [true, true, true])])
		expect(rows(flow, 'h', { job: allGood })[1].choose).toMatchObject({
			unit: 'iteration',
			count: 3
		})
	})

	it('shows the size of the input list but only offers attempted iterations as restart points', () => {
		const batch = loop('h', [script('i')])
		if (batch.value.type === 'forloopflow')
			batch.value.iterator = { type: 'javascript', expr: 'results.a' }
		const flow = [script('a'), batch]
		const job = run(flow, [
			ok('a'),
			{ ...many('h', [true, true, false]), flow_jobs_labels: ['A', 'B', 'C'] }
		])
		const moduleStates = { a: { type: 'Success' as const, args: {}, result: [1, 2, 3, 4] } }
		const [, retry, choose] = rows(flow, 'h', { job, moduleStates, through: 'h' })
		expect(preferredIteration(job, job.flow_status!.modules[1])).toBe(2)
		expect(retry.label).toBe('From iteration 3 (C) through step h')
		expect(retry.description).toBe('Keep iterations 1–2. Continue from item 3 of 4.')
		expect(choose.choose).toMatchObject({ count: 3, items: 4 })
	})

	it('reads the iterations from the run on screen when the job does not list them', () => {
		const flow = [script('a'), loop('h', [script('i')])]
		const job = run(flow, [ok('a'), { id: 'h', type: 'Failure' }])
		const moduleStates = {
			h: {
				type: 'Failure' as const,
				args: {},
				flow_jobs: ['j0', 'j1'],
				flow_jobs_success: [true, false]
			}
		}
		expect(rows(flow, 'h', { job, moduleStates })[1]).toMatchObject({
			label: 'From iteration 2 of step h to the end',
			description: 'Keep iteration 1. Run item 2 and any remaining items.'
		})
	})

	it('keeps the second row of a loop that is the first step', () => {
		const flow = [loop('h', [script('i')]), script('b')]
		const job = run(flow, [many('h', [true, false]), { id: 'b', type: 'WaitingForPriorSteps' }])
		expect(rows(flow, 'h', { job }).map((row) => row.label)).toEqual([
			'From iteration 2 of step h to the end'
		])
	})

	it('offers the failed child only the loop retry that keeps every successful iteration', () => {
		const flow = [loop('h', [script('i')])]
		const h = {
			...many('h', [true, false]),
			args: {},
			flow_jobs_labels: ['A', 'B'],
			selectedForloopIndex: 1
		}
		const moduleStates = { h, i: { type: 'Failure' as const, args: {} } }
		const context = { job: run(flow, [h]), moduleStates, through: 'i' }
		const [retry] = rows(flow, 'h', context)
		expect(rows(flow, 'i', context)).toEqual([
			{
				...retry,
				label: 'Restart B (item 2)',
				description:
					'Keep iteration 1. Repeat item 2 from the start, including successful steps. Continue through step i.'
			}
		])

		expect(rows([loop('h', [script('i')], true)], 'i', context)).toMatchObject([{ disabled: true }])
		const edited = loop('h', [script('i')])
		if (edited.value.type === 'forloopflow')
			edited.value.iterator = { type: 'javascript', expr: '[3, 2, 1]' }
		expect(rows([edited], 'i', context)).toMatchObject([{ disabled: true }])
		const skipped = { ...h, ...many('h', [true, false, true, false]), selectedForloopIndex: 3 }
		expect(
			rows(flow, 'i', {
				job: run(flow, [skipped]),
				moduleStates: { ...moduleStates, h: skipped }
			})
		).toMatchObject([{ disabled: true }])
	})

	it('offers branches run in sequence from the first branch that did not succeed', () => {
		const flow = [script('a'), allBranches('c', ['Charge', 'Refund', ''], false)]
		const job = run(flow, [ok('a'), many('c', [true, false, false])])
		expect(rows(flow, 'c', { job })).toMatchObject([
			{ description: expect.stringMatching(/Every branch runs again\.$/) },
			{
				label: 'From branch "Refund" of step c to the end',
				description: 'The branch before it keeps its result.',
				restartedFrom: { flow_job_id: 'run-1', step_id: 'c', branch_or_iteration_n: 1 }
			},
			{ choose: { unit: 'branch', labels: ['Charge', 'Refund', ''] } }
		])
		const laterBranch = run(flow, [ok('a'), many('c', [true, true, false])])
		expect(rows(flow, 'c', { job: laterBranch })[1]).toMatchObject({
			label: 'From branch 3 of step c to the end',
			description: 'The branches before it keep their results.'
		})
	})

	it('offers a parallel step its failed iterations or branches only', () => {
		const loopFlow = [script('a'), loop('h', [script('i')], true)]
		const loopJob = run(loopFlow, [ok('a'), many('h', [false, true, false])])
		expect(rows(loopFlow, 'h', { job: loopJob })[1]).toEqual({
			label: 'From step h to the end, failed iterations only',
			description: 'The 2 failed iterations run from the start. The others keep their results.',
			disabled: false,
			restartedFrom: {
				flow_job_id: 'run-1',
				step_id: 'h',
				branch_or_iteration_n: 0,
				failed_only: true
			}
		})

		const branchFlow = [script('a'), allBranches('c', ['Charge', 'Refund'], true)]
		const branchJob = run(branchFlow, [ok('a'), many('c', [true, false])])
		expect(rows(branchFlow, 'c', { job: branchJob })[1]).toMatchObject({
			label: 'From step c to the end, failed branches only',
			description: 'The failed branch runs from the start. The others keep their results.'
		})

		// Nothing succeeded: the first row already runs everything again.
		const allFailed = run(loopFlow, [ok('a'), many('h', [false, false])])
		expect(rows(loopFlow, 'h', { job: allFailed })).toHaveLength(1)
	})

	it('can resume parallel failures at the failed step only while the loop is still parallel', () => {
		const loopBody = [script('prepare'), script('send')]
		const flow = [loop('h', loopBody, true)]
		const job = run(flow, [many('h', [true, false])])
		expect(rows(flow, 'h', { job })[1].restartedFrom).toMatchObject({
			step_id: 'h',
			failed_only: true,
			from_failed_step: true
		})
		expect(rows([loop('h', loopBody)], 'h', { job })).toEqual([])
	})
})
