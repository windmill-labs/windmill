import { describe, expect, it } from 'vitest'
import { inlineObject, inputFields, safeInputs } from './inputFields'

it('distinguishes recorded inputs that share a form title', () => {
	const amount = { type: 'number' as const, title: 'Amount' }
	const schema = { properties: { paid: amount, due: amount } }
	expect(inputFields({ paid: 0, due: 25 }, schema).map((field) => field.label)).toEqual([
		'Amount (paid)',
		'Amount (due)'
	])
	expect(inputFields({ paid: 0 }, schema)[0].label).toBe('Amount')
})

it('orders only recorded keys by the original form and keeps unrecognized values', () => {
	const fields = inputFields(
		{ extra: null, enabled: false, count: 0, note: '' },
		{
			order: ['note', 'absent', 'note', 'count'],
			properties: { enabled: { type: 'boolean' }, absent: { type: 'number', default: 10 } }
		}
	)
	expect(fields.map(({ key, value }) => [key, value])).toEqual([
		['note', ''],
		['count', 0],
		['enabled', false],
		['extra', null]
	])
})

it('masks nested passwords in the display copy and leaves the original intact', () => {
	const credentials = [{ token: 'example' }, { token: '$var:u/me/key' }]
	const safe = safeInputs(
		{ credentials },
		{
			properties: {
				credentials: {
					type: 'array',
					items: {
						type: 'object',
						properties: {
							token: { type: 'string', password: true }
						}
					}
				}
			}
		}
	)
	expect(safe.credentials).toEqual([{ token: '<hidden>' }, { token: '$var:u/me/key' }])
	expect(credentials[0].token).toBe('example')
})

describe('inlineObject', () => {
	it('inlines small flat objects only', () => {
		expect(inlineObject({ id: 'INV-82', amount: 0 })).toEqual([
			['id', 'INV-82'],
			['amount', 0]
		])
		expect(inlineObject({ a: { b: 1 } })).toBeUndefined()
		expect(inlineObject({ api_key: 'x' })).toBeUndefined()
		expect(inlineObject({ value: 'x' }, undefined, 'credentials')).toBeUndefined()
		expect(inlineObject({ v: '$var:u/a/b' })).toBeUndefined()
		expect(inlineObject({ v: '<hidden>' })).toBeUndefined()
		expect(
			inlineObject({ id: 1 }, { type: 'object', format: 'resource-postgresql' } as any)
		).toBeUndefined()
		expect(
			inlineObject({ id: 1 }, {
				type: 'object',
				properties: { p: { type: 'string', password: true } }
			} as any)
		).toBeUndefined()
	})
})
