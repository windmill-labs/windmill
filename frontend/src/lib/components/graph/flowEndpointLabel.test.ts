import { describe, expect, it } from 'vitest'
import { resultPreview, resultValueLabel, runInputLabel } from './flowEndpointLabel'

const amount = { properties: { amount: { type: 'number', title: 'Expense amount' } } }

describe('runInputLabel', () => {
	it('names a single numeric input with its recorded title', () => {
		expect(runInputLabel({ amount: 1250 }, amount)).toBe('Expense amount · 1250')
	})

	it('shows nothing without the schema the run started with', () => {
		expect(runInputLabel({ amount: 1250 }, undefined)).toBeUndefined()
	})

	it('hides secrets, sensitive names and strings', () => {
		expect(
			runInputLabel({ amount: 1 }, { properties: { amount: { type: 'number', password: true } } })
		).toBeUndefined()
		expect(
			runInputLabel({ pin: 1234 }, { properties: { pin: { type: 'integer' } } })
		).toBeUndefined()
		expect(runInputLabel({ amount: '1250' }, amount)).toBeUndefined()
	})
})

describe('resultValueLabel', () => {
	it('keeps a few plain words or a scalar', () => {
		expect(resultValueLabel('Needs review')).toBe('Needs review')
		expect(resultValueLabel(42)).toBe('42')
	})

	it('drops objects and anything shaped like an id, token or reference', () => {
		expect(resultValueLabel({ refund: 125 })).toBeUndefined()
		expect(resultValueLabel('sk_live_4eC39HqLyjWDarjtT1')).toBeUndefined()
		expect(resultValueLabel('$var:u/admin/secret')).toBeUndefined()
		expect(resultValueLabel('ops@example.com')).toBeUndefined()
	})
})

describe('resultPreview', () => {
	it('preserves zero and false and omits the contents of table cells', () => {
		expect(resultPreview(null)).toBe('No value')
		expect(resultPreview({ reason: 'WINDMILL_TOO_BIG' })).toBeUndefined()
		expect(resultPreview({ fee: 0, applied: false })).toEqual({
			kind: 'object',
			count: 2,
			fields: [
				['fee', '0'],
				['applied', 'false']
			]
		})
		expect(resultPreview([{ email: 'person@example.com' }])).toEqual({
			kind: 'table',
			rows: 1,
			columns: 1
		})
	})
	it('counts data rows without the header and uses the columns of the rendered table', () => {
		const table = { kind: 'table', rows: 2, columns: 2 }
		expect(
			resultPreview([
				['invoice', 'total'],
				['A', 1],
				['B', 0]
			])
		).toEqual(table)
		expect(resultPreview([{ a: 1 }, { b: 2 }])).toEqual(table)
		expect(resultPreview({ 'table-col': { a: [1, 2], b: [3] } })).toEqual(table)
		expect(resultPreview([{ s3: 'object' }])).toEqual({ kind: 'list', count: 1 })
		expect(resultPreview([{ id: 1 }, null])).toEqual({ kind: 'list', count: 2 })
	})

	it('shows only the shape when any field is private, masked or complex', () => {
		for (const hidden of [
			{ pin: 1234 },
			{ name: '<hidden>' },
			{ invoice: { net: 3 } },
			{ x: '$var:a' }
		]) {
			expect(resultPreview({ fee: 2, ...hidden })).toEqual({ kind: 'object', count: 2 })
		}
	})
})
