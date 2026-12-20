import { expect, it } from 'vitest'
import { quickjsReady } from '$lib/utils/quickjsEval.svelte'
import { StepsInputArgs } from './stepsInputArgs.svelte'

it('blocks unresolved expressions in step tests unless the expression or an override supplies a value', async () => {
	await quickjsReady()
	const args = new StepsInputArgs()
	const evaluate = (expr: string) =>
		args.initializeFromSchema(
			{
				id: 'b',
				value: {
					type: 'rawscript',
					language: 'bun',
					content: '',
					input_transforms: { amount: { type: 'javascript', expr } }
				}
			},
			{ properties: { amount: {} } },
			{ flow_input: {}, priorIds: { a: undefined }, previousId: 'a', hasResume: false }
		)
	expect(evaluate('179bad')?.message).toContain('Invalid expression')
	expect(evaluate('variable("f/example/amount")')?.message).toContain('flow run')
	expect(evaluate('results.a.amount')).toMatchObject({ input: 'amount', waitsFor: 'a' })
	expect(evaluate('results.a?.amount ?? 0')).toBeUndefined()
	expect(args.getStepArgs('b')).toEqual({ amount: 0 })
	args.setStepInputArgs('b', 'amount', false)
	expect(evaluate('179bad')).toBeUndefined()
	expect(args.getStepArgs('b')).toEqual({ amount: false })
})
