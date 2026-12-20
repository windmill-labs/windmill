import { expect, it } from 'vitest'
import type { FlowModule } from '$lib/gen'
import { describeStepChange, stepDifferences } from './stepReview'

it('summarizes a numeric rule without exposing literal strings from other conditions', () => {
	const rule = (...expressions: string[]): FlowModule => ({
		id: 'limit',
		value: {
			type: 'branchone',
			default: [],
			branches: expressions.map((expr) => ({ expr, modules: [] }))
		}
	})
	expect(describeStepChange(rule('flow_input.amount > 100'), rule('flow_input.amount > 250'))).toBe(
		'amount > 100 → amount > 250'
	)
	expect(
		describeStepChange(rule('flow_input.code === "old"'), rule('flow_input.code === "new"'))
	).toBe('Conditions changed')
	expect(describeStepChange(rule('flow_input.code === "old"'), rule())).toBe('Conditions changed')
})

it('names the changed input without showing its static values in the review list', () => {
	const notify = (value: string): FlowModule => ({
		id: 'notify',
		value: {
			type: 'script',
			path: 'f/ops/notify',
			input_transforms: { recipient: { type: 'static', value } }
		}
	})
	expect(describeStepChange(notify('old@example.invalid'), notify('new@example.invalid'))).toBe(
		'Changed input · recipient'
	)
	const changed = notify('new@example.invalid')
	expect(stepDifferences(notify('old@example.invalid'), changed)?.rows).toMatchObject([
		{ label: 'Input · recipient', after: '"new@example.invalid"' }
	])
	expect(
		stepDifferences(notify('old@example.invalid'), {
			...changed,
			timeout: { type: 'static', value: 10 }
		})
	).toBeUndefined()
})
