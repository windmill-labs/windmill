import { expect, it } from 'vitest'
import { createBranchOneModule, createIdentityModule as step } from '../flowDiff.testUtils'
import { throughStep } from './throughStep'
import { whyStepDidNotRun } from './stepRunReason'

it('distinguishes steps outside a partial test from steps in an unchosen branch', () => {
	const route = createBranchOneModule(
		'gate',
		[step('c')],
		[{ expr: 'true', modules: [step('a'), step('b')] }]
	)
	const job = { canceled: false, raw_flow: { modules: [route] } }
	const partial = { ...job, raw_flow: throughStep(job.raw_flow, 'a')?.value }
	const states = { gate: { branchChosen: 1 } }
	expect(whyStepDidNotRun('b', partial, states, 'a')).toContain('up to step a')
	expect(whyStepDidNotRun('b', job, states)).toBeUndefined()
	expect(whyStepDidNotRun('c', job, states)).toBe('This run took another branch.')
	expect(whyStepDidNotRun('b', job, { gate: { branchChosen: 0 } })).toBe(
		'This run took another branch.'
	)
	expect(whyStepDidNotRun('c', job, {})).toBeUndefined()
	expect(whyStepDidNotRun('c', { ...job, canceled: true }, states)).toContain('canceled')
})
