import { describe, expect, it } from 'vitest'
import type { Schema } from '$lib/common'
import { saveInputField } from './inputField'

const schema: Schema = {
	$schema: undefined,
	type: 'object',
	properties: { amount: { type: 'number', default: 40 }, note: { type: 'string' } },
	required: ['amount']
}

describe('editing a flow input', () => {
	it('renames the field without losing its position, requirement or one-off value', () => {
		const next = saveInputField(
			schema,
			{ amount: 52, note: 'order' },
			'amount',
			'refund',
			{ type: 'number', default: 60 },
			true
		)
		expect(next.schema.order).toEqual(['refund', 'note'])
		expect(next.schema.required).toEqual(['refund'])
		expect(next.schema.properties).not.toHaveProperty('amount')
		expect(next.args).toEqual({ refund: 52, note: 'order' })
	})

	it('uses the new default when the old default was untouched or the type changed', () => {
		const property = { type: 'number', default: 60 }
		const changed = saveInputField(schema, { amount: 40 }, 'amount', 'amount', property, false)
		expect(changed.args.amount).toBe(60)
		expect(changed.schema.required).toEqual([])
		const retyped = saveInputField(
			schema,
			{ amount: 52 },
			'amount',
			'amount',
			{ type: 'string', default: 'pending' },
			false
		)
		expect(retyped.args.amount).toBe('pending')
	})
})
