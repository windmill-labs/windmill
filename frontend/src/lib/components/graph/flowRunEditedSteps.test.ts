import { describe, expect, it } from 'vitest'
import type { FlowModule, FlowValue } from '$lib/gen'
import { describeStepChange } from '$lib/components/flows/stepReview'
import {
	changedRunSettings,
	staleStepIds,
	stepRevision,
	stepsEditedSinceRun
} from './flowRunEditedSteps'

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
	const unchanged = { changed: [], renamed: [], added: [], reordered: new Set() }

	it('invalidates results that use a changed pin and ignores disabled pins', () => {
		const source = script('a', 'x')
		const use = script('b', 'y', {
			input_transforms: { amount: { type: 'javascript', expr: 'results.a' } }
		})
		const pinned = (return_value: number, enabled = true) =>
			flow({ ...source, mock: { enabled, return_value, preview_only: true } }, use)
		const run = pinned(125)
		const draft = pinned(400)
		const { changed } = stepsEditedSinceRun(run, draft)
		expect(staleStepIds(draft, changed)).toEqual(new Set(['a', 'b']))
		expect(stepRevision(run)).not.toBe(stepRevision(draft))
		expect(stepsEditedSinceRun(run, flow(source, use)).changed).toEqual(['a'])
		expect(stepsEditedSinceRun(flow(source, use), pinned(125, false))).toEqual(unchanged)
	})

	it('marks reordered siblings without mistaking additions or removals for moves', () => {
		const [a, b, c, d] = ['a', 'b', 'c', 'd'].map((id) => script(id, 'x'))
		const run = flow(a, b, c)
		const swapped = flow(b, a, c)
		const { changed, reordered } = stepsEditedSinceRun(run, swapped)
		expect(changed).toEqual(['a', 'b'])
		expect(staleStepIds(swapped, changed, reordered)).toEqual(new Set(['a', 'b', 'c']))
		expect(stepRevision(run)).not.toBe(stepRevision(swapped))
		expect(stepsEditedSinceRun(run, flow(b, c, d))).toEqual({
			...unchanged,
			changed: ['a'],
			added: ['d']
		})
		expect(stepsEditedSinceRun(flow(loop('l', [a, b])), flow(loop('l', [b, a]))).changed).toEqual([
			'l',
			'a',
			'b'
		])
	})

	it('reports nothing when the editor only dropped the lock of a step', () => {
		const run = flow(script('a', 'x', { lock: '{}\n//bun.lock\n<empty>' }))
		const edited = flow(script('a', 'x', { lock: undefined }))
		expect(stepsEditedSinceRun(run, edited)).toEqual(unchanged)
		expect(stepRevision(run)).toBe(stepRevision(edited))
		expect(stepRevision(flow(script('a', '...')))).toBeUndefined()
		expect(stepRevision(flow(script('a', 'y')))).not.toBe(stepRevision(edited))
	})

	it('reads an asset the server returns with a null access type as unchanged', () => {
		const stripe = { kind: 'resource', path: 'f/billing/stripe' }
		const run = flow(script('a', 'x', { assets: [{ ...stripe, access_type: null }] }))
		const editor = flow(script('a', 'x', { assets: [stripe] }))
		expect(stepsEditedSinceRun(run, editor)).toEqual(unchanged)
		expect(stepRevision(run)).toBe(stepRevision(editor))
	})

	it('reads an unset input the server returns as a null value as unchanged', () => {
		const inputs = (model: Record<string, unknown>) => ({ input_transforms: { model } })
		const run = flow(script('a', 'x', inputs({ type: 'static', value: null })))
		const editor = flow(script('a', 'x', inputs({ type: 'static', value: undefined })))
		expect(stepsEditedSinceRun(run, editor)).toEqual(unchanged)
		expect(stepRevision(run)).toBe(stepRevision(editor))
		const edited = script('a', 'y', inputs({ type: 'static' }))
		expect(describeStepChange(run.modules[0], edited)).toBe('Code changed')
	})

	it('reports the edited step and not the loop around it', () => {
		const run = flow(script('a', 'x'), loop('b', [script('c', 'x')]))
		const edited = flow(script('a', 'x'), loop('b', [script('c', 'y')]))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ ...unchanged, changed: ['c'] })
	})

	it('reports a loop whose own settings changed, and a step added to it', () => {
		const run = flow(loop('b', [script('c', 'x')]))
		const edited = flow(loop('b', [script('c', 'x'), script('d', 'x')], true))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ ...unchanged, changed: ['b'], added: ['d'] })
	})

	it('ignores worker defaults on a branch but still detects a changed condition', () => {
		const branch = (expr: string, extra = {}) =>
			flow({
				id: 'a',
				value: { type: 'branchone', default: [], branches: [{ expr, modules: [], ...extra }] }
			})
		const run = branch('flow_input.total > 10', { parallel: true, skip_failure: false })
		expect(stepsEditedSinceRun(run, branch('flow_input.total > 10')).changed).toEqual([])
		expect(stepRevision(run)).toEqual(stepRevision(branch('flow_input.total > 10')))
		expect(stepRevision(run)).not.toEqual(stepRevision(branch('flow_input.total > 20')))
		expect(stepsEditedSinceRun(run, branch('flow_input.total > 20')).changed).toEqual(['a'])
	})

	it('neutralizes old paths through a changed route without affecting its siblings', () => {
		const route = {
			id: 'b',
			value: {
				type: 'branchone',
				branches: [{ expr: 'flow_input.amount > 1', modules: [loop('c', [script('d', '')])] }],
				default: [script('e', '')]
			}
		} as FlowModule
		const edited = flow(script('a', ''), route, script('f', ''))
		expect(staleStepIds(edited, ['b'])).toEqual(new Set(['b', 'c', 'd', 'e']))
		expect(staleStepIds(edited, ['d'])).toEqual(new Set(['d']))
	})

	it('withdraws a decision when the step feeding it changes, through a loop and a mapping', () => {
		const draft = flow(
			loop('total', [script('price', '')]),
			script('sum', '', {
				input_transforms: { items: { type: 'javascript', expr: 'results.total' } }
			}),
			{
				id: 'check',
				value: {
					type: 'branchone',
					branches: [{ expr: "results['sum'] > 500", modules: [script('approve', '')] }],
					default: []
				}
			} as FlowModule,
			script('unrelated', '')
		)
		expect(staleStepIds(draft, ['price'])).toEqual(new Set(['price', 'sum', 'check', 'approve']))
	})

	it('counts changes to the return rule and flow variables without flagging empty defaults', () => {
		const run = flow(script('a', ''))
		const draft = { ...run, early_return: 'a', flow_env: { limit: 500 } }
		expect(changedRunSettings(run, draft)).toEqual(['Early return', 'Flow variables'])
		expect(stepRevision(run)).not.toBe(stepRevision(draft))
		expect(stepRevision(run)).toBe(
			stepRevision({ ...run, flow_env: {}, skip_expr: '', chat_input_enabled: false })
		)
	})

	it('reports a step whose name alone changed as renamed', () => {
		const run = flow(script('a', 'x'), script('b', 'x'))
		const edited = flow({ ...script('a', 'x'), summary: 'Fetch' }, {
			...script('b', 'y'),
			summary: 'Send'
		} as FlowModule)
		expect(stepsEditedSinceRun(run, edited)).toEqual({
			...unchanged,
			changed: ['b'],
			renamed: ['a']
		})
	})

	it('reports a removed step as changed', () => {
		const run = flow(script('a', 'x'), script('b', 'x'))
		const edited = flow(script('a', 'x'))
		expect(stepsEditedSinceRun(run, edited)).toEqual({ ...unchanged, changed: ['b'] })
	})
})
