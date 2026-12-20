import { expect, it } from 'vitest'
import { summarizeInputs } from './runLabel'

it('matches saved form labels and order without exposing hidden values in history search', () => {
	const args = { code: 'private value', total: 0, _MODULES: ['internal'] }
	expect(
		summarizeInputs(args, {
			order: ['total', 'code'],
			properties: {
				total: { type: 'number', title: 'Amount' },
				code: { type: 'string', password: true }
			}
		})
	).toBe('Amount: 0 · Code: <hidden>')
})

it('keeps sensitive fields and references out of summaries without a saved form', () => {
	expect(
		summarizeInputs({ api_token: 'private', connection: '$res:u/alice/key', order_id: 'ORD-1042' })
	).toBe('Api token: <hidden> · Connection: <hidden> · Order ID: ORD-1042')
})
