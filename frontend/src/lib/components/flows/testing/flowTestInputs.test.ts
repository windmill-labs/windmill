import { describe, expect, it } from 'vitest'
import { draftInputValues, prepareFlowTestInputs } from './flowTestInputs'

describe('testing a flow before opening Inputs', () => {
	it('omits a cleared required value only from the preview and keeps valid falsy inputs', () => {
		const schema = {
			properties: {
				amount: { type: 'number', default: 1420 },
				discount: { type: 'number' },
				notify: { type: 'boolean' },
				note: { type: 'string', nullable: true }
			},
			required: ['amount', 'discount', 'notify', 'note']
		}
		const args = { amount: null, discount: 0, notify: false, note: null }
		expect(draftInputValues(schema, args)).toEqual({ discount: 0, notify: false, note: null })
		expect(prepareFlowTestInputs(schema, args)).toEqual({ name: 'amount', message: 'Required' })
	})

	it('uses the form defaults, keeps edits and omits hidden required inputs', () => {
		const args = { count: 0, email: 'old' }
		const problem = prepareFlowTestInputs(
			{
				properties: {
					count: { type: 'number', default: 10 },
					notify: { type: 'boolean' },
					email: { type: 'string', format: 'email', showExpr: 'fields.notify' },
					mode: { type: 'string', enum: ['fast', 'slow'] },
					limit: { type: 'number', default: 15 }
				},
				required: ['notify', 'email', 'mode']
			},
			args
		)
		expect(problem).toBeUndefined()
		expect(args).toEqual({ count: 0, notify: false, mode: 'fast', limit: 15 })
	})

	it('reports the first visible error in form order and respects a cleared default', () => {
		const schema = {
			properties: {
				amount: { type: 'number', min: 1 },
				order: {
					type: 'string',
					default: 'ORD-1',
					pattern: '^ORD-',
					customErrorMessage: 'Use an order ID'
				}
			},
			order: ['order', 'amount'],
			required: ['order']
		}
		const args = { amount: 0, order: '' }
		expect(prepareFlowTestInputs(schema, args)).toEqual({
			name: 'order',
			message: 'Required'
		})
		args.order = '123'
		expect(prepareFlowTestInputs(schema, args)).toEqual({
			name: 'order',
			message: 'Use an order ID'
		})
		args.order = 'ORD-123'
		expect(prepareFlowTestInputs(schema, args)).toMatchObject({ name: 'amount' })
	})
})
