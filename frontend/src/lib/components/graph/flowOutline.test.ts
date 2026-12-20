import type { FlowModule } from '$lib/gen'
import { expect, it } from 'vitest'
import { outlineStructure } from './flowOutline'

const step = (id: string): FlowModule => ({ id, value: { type: 'identity' } })
const route = (id: string, primary: FlowModule, fallback: FlowModule): FlowModule => ({
	id,
	value: {
		type: 'branchone',
		branches: [{ expr: 'true', modules: [primary] }],
		default: [fallback]
	}
})
const dispatch: FlowModule = {
	id: 'dispatch',
	value: {
		type: 'branchall',
		parallel: true,
		branches: [
			{ modules: [step('pack')] },
			{ modules: [route('destination', step('customs'), step('courier'))] }
		]
	}
}
const flow = outlineStructure([route('paid', dispatch, step('remind')), step('report')])

it('folds wide choices without counting sequential steps as extra columns', () => {
	expect(flow.width).toBe(4)
	expect(flow.deep).toBe(true)
	expect(flow.steps.get('dispatch')?.children).toBe(4)
})

it('keeps the path to a step including the default branch and the parallel lane', () => {
	expect(flow.steps.get('courier')?.parents).toEqual([
		{ id: 'paid', branch: 1 },
		{ id: 'dispatch', branch: 1 },
		{ id: 'destination', branch: 0 }
	])
})
