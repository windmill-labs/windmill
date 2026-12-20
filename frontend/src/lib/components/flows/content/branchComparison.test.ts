import { describe, expect, it } from 'vitest'
import { comparisonExpr, comparisonFields, parseComparison } from './branchComparison'

describe('branch comparisons', () => {
	it('preserves the operator, literal type and exact spelling of editable conditions', () => {
		for (const expr of [
			'flow_input.amount >= -1.50',
			'results.a.amount > 1000',
			'flow_input.priority !== false',
			'flow_input.name === "A \\"quote\\""'
		]) {
			expect(comparisonExpr(parseComparison(expr)!)).toBe(expr)
		}
	})

	it('keeps JavaScript, implicit coercion and unrepresentable strings in the code editor', () => {
		for (const expr of [
			'flow_input.amount > 1000 && results.a.ready',
			'flow_input.amount == 10',
			'flow_input.name === "two\\nlines"',
			'flow_input.amount > 5 /* keep */'
		]) {
			expect(parseComparison(expr)).toBeUndefined()
		}
	})

	it('only offers usable references and never inserts untrusted field text as code', () => {
		const fields = comparisonFields(
			{ amount: { type: 'integer' }, 'total || true': { type: 'number' } },
			{ a: { paid: false, items: [] } }
		)
		expect(fields.map((f) => f.value)).toEqual(['flow_input.amount', 'results.a.paid'])
		const amount = parseComparison('flow_input.amount > 1000')!
		expect(comparisonExpr({ ...amount, text: '' })).toBeUndefined()
		expect(comparisonExpr({ ...amount, text: '1 || true' })).toBeUndefined()
	})
})
