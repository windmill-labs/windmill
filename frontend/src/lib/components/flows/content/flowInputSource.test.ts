import { describe, expect, it } from 'vitest'
import {
	fieldsFromExample,
	importFields,
	matchingValues,
	newFieldTestValues,
	testValuesJson
} from './flowInputSource'

describe('using an example in flow inputs', () => {
	it('only fills compatible editable fields supplied by the example', () => {
		const schema = {
			properties: {
				amount: { type: 'number' },
				active: { type: 'boolean' },
				note: { type: 'string', default: 'keep' },
				count: { type: 'integer' },
				region: { type: 'string', disabled: true, default: 'eu' }
			}
		}
		expect(
			matchingValues(schema, {
				amount: '0',
				active: false,
				count: 'n/a',
				region: 'us',
				extra: 7
			})
		).toEqual({
			values: { amount: 0, active: false },
			undeclaredKeys: ['extra'],
			clearedKeys: ['count'],
			locked: ['region']
		})
	})

	it('adds only new definitions and never stores sample values as defaults', () => {
		const schema = {
			properties: { id: { type: 'string' }, total: { type: 'number', default: 10 } },
			order: ['total', 'id'],
			required: ['id']
		}
		const source = fieldsFromExample({ total: 'ten', notify: true, contact: 'me@example.org' })
		const { added, next } = importFields(schema, source)
		expect(added).toEqual(['notify', 'contact'])
		expect(next.properties).toEqual({
			...schema.properties,
			notify: { type: 'boolean' },
			contact: { type: 'string' }
		})
		expect(next.order).toEqual(['total', 'id', 'notify', 'contact'])
		expect(next.required).toEqual(['id'])
	})

	it('only fills selected new fields without overwriting existing test values', () => {
		const schema = { properties: { amount: { type: 'number' } } }
		const example = { amount: 'ten', count: 0, notify: false, note: 'skip', region: 'us' }
		const fields = importFields(schema, fieldsFromExample(example), {
			'["amount"]': true,
			'["note"]': false
		})
		expect(newFieldTestValues(fields, example, { region: 'eu' })).toEqual({
			count: 0,
			notify: false
		})
	})

	it('reviews nested changes independently and preserves field metadata', () => {
		const address = {
			type: 'object',
			properties: {
				country: { type: 'string' },
				zip: { type: 'string', title: 'Postal code', pattern: '^\\d+$' }
			},
			required: ['country']
		}
		const schema = { properties: { address, amount: { type: 'number', default: 10 } } }
		const source = fieldsFromExample({ address: { zip: 10023, city: 'NY' }, amount: 'ten' })
		const { next, changes } = importFields(schema, source)
		expect(next.properties).toEqual(schema.properties)
		expect(changes.map((c) => c.label)).toEqual(['address.zip', 'address.city', 'amount'])
		const selected = importFields(schema, source, { [changes[0].id]: true }).next
		expect(selected.properties).toEqual({
			...schema.properties,
			address: {
				...address,
				properties: {
					country: address.properties.country,
					zip: { type: 'integer', title: 'Postal code' }
				}
			}
		})
	})

	it('keeps locked and nested sensitive values out of the editable JSON', () => {
		const schema = {
			properties: {
				amount: { type: 'number', default: 40 },
				region: { type: 'string', disabled: true },
				auth: { type: 'object', properties: { key: { type: 'string', password: true } } }
			}
		}
		const retained = { region: 'eu', auth: { key: 'secret' } }
		const editor = testValuesJson(schema, { ...retained, amount: 0 })
		expect(JSON.parse(editor.initialCode)).toEqual({ amount: 0 })
		expect(editor.retained).toEqual(retained)
	})
})
