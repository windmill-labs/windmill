import { describe, expect, it } from 'vitest'
import {
	createBranchAllModule,
	createBranchOneModule,
	createIdentityModule as step,
	createWhileloopModule
} from '../flowDiff.testUtils'
import { throughStep } from './throughStep'

describe('throughStep', () => {
	it('refuses missing, ambiguous and non-sequential targets', () => {
		const flow = { modules: [step('a'), step('a')], failure_module: step('failure') }
		expect(throughStep(flow, 'missing')).toBeUndefined()
		expect(throughStep(flow, 'a')).toBeUndefined()
		expect(throughStep(flow, 'failure')).toBeUndefined()
	})

	it('keeps predicate order but never runs steps in a different branch or beyond the target', () => {
		const branch = createBranchOneModule(
			'b',
			[step('f')],
			[
				{ expr: 'first', modules: [step('c')] },
				{ expr: 'second', modules: [step('d'), step('e')] }
			]
		)
		const flow = { modules: [step('a'), branch, step('g')] }
		const original = structuredClone(flow)
		expect(throughStep(flow, 'd')?.value.modules).toEqual([
			step('a'),
			createBranchOneModule(
				'b',
				[],
				[
					{ expr: 'first', modules: [] },
					{ expr: 'second', modules: [step('d')] }
				]
			)
		])
		expect(throughStep(flow, 'b')?.value.modules).toEqual([step('a'), branch])
		expect(flow).toEqual(original)
	})

	it('ends a truncated while loop cleanly even if the exit was in the omitted suffix', () => {
		const loop = createWhileloopModule('w', [step('x'), step('y')])
		loop.stop_after_if = { expr: 'results.y.done', skip_if_stopped: false }
		const branch = createBranchAllModule('b', [{ modules: [step('a')] }, { modules: [loop] }])
		const result = throughStep({ modules: [branch] }, 'x')
		expect(result?.value.modules[0].value).toMatchObject({
			branches: [
				{ modules: [] },
				{
					modules: [
						{
							value: { modules: [step('x')], max_iterations: 1 },
							stop_after_if: { expr: 'true', skip_if_stopped: false }
						}
					]
				}
			]
		})
	})
})
