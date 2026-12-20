import { expect, it } from 'vitest'
import { mergeRunState } from './mergeRunState'

it('keeps an inner iteration selection local to its viewer when changing outer items', () => {
	const prior = {
		type: 'Failure' as const,
		args: {},
		selectedForloop: 'order-3',
		selectedForloopIndex: 2,
		selectedForLoopSetManually: true,
		selectedAttempt: 'retry'
	}
	const update = { type: 'Success' as const, args: {} }
	const child = mergeRunState(undefined, update)
	expect(mergeRunState(prior, update, true)).toEqual(prior)
	const root = mergeRunState(undefined, update)
	expect([child, root]).toEqual(Array(2).fill({ type: 'Success', args: {} }))
})

it('does not replace the chosen branch’s data with a late sibling’s response', () => {
	const current = {
		type: 'Failure' as const,
		selectedForloop: 'pack',
		job_id: 'pack',
		args: {},
		result: 'Packed'
	}
	const sibling = { ...current, selectedForloop: 'ship', job_id: 'ship', result: 'Address missing' }
	expect(mergeRunState(current, sibling)).toEqual(current)
})
