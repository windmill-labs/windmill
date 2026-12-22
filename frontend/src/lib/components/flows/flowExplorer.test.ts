import { describe, expect, it } from 'vitest'
import type { FlowModule } from '$lib/gen'
import { getModuleExprSlots, replaceId } from './flowExplorer'

describe('step id rename', () => {
	it('rewrites skip if and stop early alongside the step inputs', () => {
		const mod = {
			id: 'b',
			value: {
				type: 'rawscript',
				language: 'bun',
				content: '',
				input_transforms: { orders: { type: 'javascript', expr: 'results.a' } }
			},
			skip_if: { expr: 'results.a.length === 0' },
			stop_after_if: { expr: 'results?.a.length > 5', skip_if_stopped: false }
		} as FlowModule

		for (const slot of getModuleExprSlots(mod)) {
			slot.set(replaceId(slot.expr, 'a', 'orders'))
		}

		expect(mod.value.type === 'rawscript' && mod.value.input_transforms.orders).toEqual({
			type: 'javascript',
			expr: 'results.orders'
		})
		expect(mod.skip_if?.expr).toBe('results.orders.length === 0')
		expect(mod.stop_after_if?.expr).toBe('results?.orders.length > 5')
	})

	it('leaves ids that only share a prefix', () => {
		expect(replaceId('results.a + results.ab', 'a', 'x')).toBe('results.x + results.ab')
	})
})
