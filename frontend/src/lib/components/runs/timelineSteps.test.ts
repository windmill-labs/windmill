import { expect, it } from 'vitest'
import { iterationTimings, timedMember, timelineSteps } from './timelineSteps'

it('matches a parallel job by its recorded ID, keeping the enclosing iteration', () => {
	const [, parallel, item] = timelineSteps([
		{
			id: 'orders',
			value: {
				type: 'forloopflow',
				iterator: { type: 'static', value: [] },
				skip_failures: false,
				modules: [
					{
						id: 'ship',
						value: {
							type: 'branchall',
							parallel: true,
							branches: [
								{ summary: 'Packing', modules: [] },
								{ summary: 'Delivery', modules: [{ id: 'customs', value: { type: 'identity' } }] }
							]
						}
					}
				]
			}
		}
	])
	expect(item).toMatchObject({ parent: 'ship', loop: 'orders' })
	const state = {
		type: 'Failure' as const,
		args: {},
		flow_jobs: ['pack', 'deliver'],
		flow_jobs_success: [true, false]
	}
	expect(timedMember(parallel, state, 'deliver')).toMatchObject({
		label: 'Delivery',
		index: 1,
		failed: true
	})
	expect(timedMember(parallel, state, 'unrelated')).toBeUndefined()
})

it('never borrows a different iteration’s duration when the selected job was kept', () => {
	const rows = [{ id: 'new' }]
	expect(iterationTimings(rows, 'kept', false)).toMatchObject({ subItems: [], collapsible: true })
	expect(iterationTimings(rows, 'kept', true).subItems).toEqual(rows)
})
