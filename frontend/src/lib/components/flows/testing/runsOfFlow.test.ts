import { describe, expect, it } from 'vitest'
import type { FlowModule } from '$lib/gen'
import {
	matchesStepTest,
	previewStep,
	runOfFlowTest,
	scriptSteps,
	shorterPreviewEnd,
	singleAiStep,
	topLevelSteps
} from './runsOfFlow'

function script(id: string): FlowModule {
	return {
		id,
		value: { type: 'rawscript', language: 'bun', content: '', input_transforms: {} }
	} as FlowModule
}

function loop(id: string, modules: FlowModule[]): FlowModule {
	return {
		id,
		value: {
			type: 'forloopflow',
			iterator: { type: 'javascript', expr: 'results.a' },
			skip_failures: false,
			modules
		}
	} as FlowModule
}

function agent(id: string, tools: FlowModule[] = []): FlowModule {
	return { id, value: { type: 'aiagent', input_transforms: {}, tools } } as FlowModule
}

const ran = (...modules: FlowModule[]) => topLevelSteps({ modules })

it('labels only a shorter preview of the same top-level steps, excluding a final sleep slot', () => {
	const draft = { modules: [script('a'), script('b'), script('c')] }
	const shorter = ran(
		script('a'),
		{ ...script('b'), sleep: { type: 'static', value: 1 } },
		{ id: 'b-v', value: { type: 'identity' } }
	)
	expect(shorterPreviewEnd('flowpreview', shorter, draft)).toBe('b')
	expect(shorterPreviewEnd('flowpreview', ran(...draft.modules), draft)).toBeUndefined()
	expect(shorterPreviewEnd('flowpreview', ran(script('b')), draft)).toBeUndefined()
	expect(shorterPreviewEnd('flow', shorter, draft)).toBeUndefined()
})

describe('runOfFlowTest', () => {
	const flow = { modules: [script('a'), loop('b', [script('c'), agent('d')]), agent('e')] }
	const isRun = runOfFlowTest(flow)
	const isRunOfFlow = (steps: ReturnType<typeof ran>) => isRun('flowpreview', steps)

	it('keeps a run of the whole flow, of this version or an earlier one', () => {
		expect(isRunOfFlow(ran(...flow.modules))).toBe(true)
		expect(isRunOfFlow(ran(script('a'), script('gone')))).toBe(true)
	})

	it('hides an iteration of a loop: its steps are all nested steps of the flow', () => {
		expect(isRunOfFlow(ran(script('c'), agent('d')))).toBe(false)
	})

	it('keeps a deployed run after all its steps move inside a loop', () => {
		expect(isRun('flow', ran(script('c'), agent('d')))).toBe(true)
	})

	it('distinguishes a one-script loop iteration from an AI step test', () => {
		const iteration = ran(script('c'))
		expect(isRunOfFlow(iteration)).toBe(false)
		expect(singleAiStep(iteration)).toBeUndefined()
		expect(singleAiStep(ran(agent('d')))).toBe('d')
	})

	it('hides an AI step tested alone, at the top level or nested', () => {
		expect(isRunOfFlow(ran(agent('e')))).toBe(false)
		expect(isRunOfFlow(ran(agent('d')))).toBe(false)
	})

	it('keeps the run of a flow made of one AI step', () => {
		expect(runOfFlowTest({ modules: [agent('e')] })('flowpreview', ran(agent('e')))).toBe(true)
	})

	it('keeps a run of one step that is not an AI step', () => {
		expect(isRunOfFlow(ran(script('a')))).toBe(true)
	})

	it('keeps a run whose steps are unknown or that had none', () => {
		expect(isRunOfFlow(undefined)).toBe(true)
		expect(isRunOfFlow([])).toBe(true)
	})
})

describe('previewStep', () => {
	const flow = 'u/admin/orders'

	it('only accepts an inline step immediately under the flow path that matched _FLOW_PATH', () => {
		const step = (path: string) => previewStep(flow, { script_path: path }, scriptSteps([]))
		expect(step(`${flow}/old_step`)).toBe('old_step')
		expect(step(`${flow}/`)).toBeUndefined()
		expect(step(`${flow}/other/a`)).toBeUndefined()
		expect(step('u/admin/other/a')).toBeUndefined()
		expect(previewStep('', { script_path: '/a' }, scriptSteps([]))).toBeUndefined()
	})

	it('only reuses a deployed run for the same subflow that started it', () => {
		const path = 'f/ops/check'
		const mod: FlowModule = { id: 'check', value: { type: 'flow', path, input_transforms: {} } }
		const job = { job_kind: 'flow' as const, script_path: path }
		expect(matchesStepTest(mod, job, path)).toBe(true)
		expect(matchesStepTest(mod, job)).toBe(false)
		expect(matchesStepTest(mod, { ...job, script_path: flow }, path)).toBe(false)
		expect(matchesStepTest(script('check'), job, path)).toBe(false)
	})

	it('requires an unambiguous workspace script match, even under the flow path', () => {
		const path = `${flow}/a`
		const ref = (id: string) =>
			({ id, value: { type: 'script', path, hash: '123', input_transforms: {} } }) as FlowModule
		const job = { job_kind: 'preview' as const, script_path: path, script_hash: '123' }
		expect(matchesStepTest(ref('b'), job)).toBe(true)
		expect(matchesStepTest(script('b'), job)).toBe(false)
		expect(matchesStepTest(ref('b'), { ...job, script_path: 'f/ops/other' })).toBe(false)
		expect(previewStep(flow, job, scriptSteps([ref('b')]))).toBe('b')
		expect(previewStep(flow, job, scriptSteps([ref('b'), ref('c')]))).toBeUndefined()
		expect(previewStep(flow, job, scriptSteps([]))).toBeUndefined()
		expect(
			previewStep(flow, { ...job, script_hash: '456' }, scriptSteps([ref('b')]))
		).toBeUndefined()
	})
})
