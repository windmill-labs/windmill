import { describe, expect, it } from 'vitest'
import type { FlowModule, FlowValue } from '$lib/gen'
import { stepsEditedSinceRun } from './flowRunEditedSteps'

function script(id: string, content: string, extra: Record<string, unknown> = {}): FlowModule {
	return {
		id,
		summary: id,
		value: { type: 'rawscript', language: 'bun', content, input_transforms: {}, ...extra }
	} as FlowModule
}

function loop(id: string, modules: FlowModule[], parallel = false): FlowModule {
	return {
		id,
		value: {
			type: 'forloopflow',
			iterator: { type: 'javascript', expr: 'results.a' },
			skip_failures: false,
			parallel,
			modules
		}
	} as FlowModule
}

const flow = (...modules: FlowModule[]): FlowValue => ({ modules })

describe('stepsEditedSinceRun', () => {
	it('reports nothing when the editor only dropped the lock of a step', () => {
		const run = flow(script('a', 'x', { lock: '{}\n//bun.lock\n<empty>' }))
		const edited = flow(script('a', 'x', { lock: undefined }))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ changed: [], renamed: [], added: [] })
	})

	it('reports the edited step and not the loop around it', () => {
		const run = flow(script('a', 'x'), loop('b', [script('c', 'x')]))
		const edited = flow(script('a', 'x'), loop('b', [script('c', 'y')]))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ changed: ['c'], renamed: [], added: [] })
	})

	it('reports a loop whose own settings changed, and a step added to it', () => {
		const run = flow(loop('b', [script('c', 'x')]))
		const edited = flow(loop('b', [script('c', 'x'), script('d', 'x')], true))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ changed: ['b'], renamed: [], added: ['d'] })
	})

	it('reports a step whose name alone changed as renamed', () => {
		const run = flow(script('a', 'x'), script('b', 'x'))
		const edited = flow({ ...script('a', 'x'), summary: 'Fetch' }, {
			...script('b', 'y'),
			summary: 'Send'
		} as FlowModule)
		expect(stepsEditedSinceRun(run, edited)).toEqual({
			changed: ['b'],
			renamed: ['a'],
			added: []
		})
	})

	it('reports a removed step as changed', () => {
		const run = flow(script('a', 'x'), script('b', 'x'))
		const edited = flow(script('a', 'x'))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ changed: ['b'], renamed: [], added: [] })
	})
})
