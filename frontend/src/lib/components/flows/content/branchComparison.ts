import type { Schema } from '$lib/common'
import { directInputSource } from '../propPicker/pickList'

export const operators = [
	{ value: '===', label: 'is equal to', matches: (a: number, b: number) => a === b },
	{ value: '!==', label: 'is not equal to', matches: (a: number, b: number) => a !== b },
	{ value: '>', label: 'is greater than', matches: (a: number, b: number) => a > b },
	{ value: '>=', label: 'is at least', matches: (a: number, b: number) => a >= b },
	{ value: '<', label: 'is less than', matches: (a: number, b: number) => a < b },
	{ value: '<=', label: 'is at most', matches: (a: number, b: number) => a <= b }
] as const

export type Comparison = {
	path: string
	operator: (typeof operators)[number]['value']
	kind: 'string' | 'number' | 'boolean'
	text: string
}

const fieldPath = /^(?:flow_input|results\.[A-Za-z_$][\w$]*)\.[A-Za-z_$][\w$]*$/
const numberLiteral = /^-?(?:0|[1-9]\d*)(?:\.\d+)?(?:[eE][+-]?\d+)?$/

export function comparisonExpr({ path, operator, kind, text }: Comparison): string | undefined {
	if (!fieldPath.test(path)) return
	if (kind === 'number' && (!numberLiteral.test(text) || !Number.isFinite(Number(text)))) return
	if (kind === 'boolean' && text !== 'true' && text !== 'false') return
	if (kind !== 'number' && operator !== '===' && operator !== '!==') return
	return `${path} ${operator} ${kind === 'string' ? JSON.stringify(text) : text}`
}

// Only offer fields when they can round-trip the exact expression. Everything else stays in
// the JavaScript editor, including comments, transforms and comparisons between two fields.
export function parseComparison(expr: string): Comparison | undefined {
	const match = /^(\S+) (\S+) (.+)$/.exec(expr)
	if (!match) return
	const [, path, op, literal] = match
	const operator = operators.find((item) => item.value === op)?.value
	if (!operator || !fieldPath.test(path)) return
	try {
		const value = JSON.parse(literal)
		const kind = typeof value
		if (kind !== 'number' && kind !== 'string' && kind !== 'boolean') return
		if (kind === 'string' && /[\r\n]/.test(value)) return
		const comparison: Comparison = {
			path,
			operator,
			kind,
			text: kind === 'string' ? value : literal
		}
		if (comparisonExpr(comparison) === expr) return comparison
	} catch {
		return
	}
}

export function comparisonFields(
	properties: Schema['properties'] = {},
	results: Record<string, unknown>,
	current?: Comparison,
	summaries?: Record<string, string | undefined>
) {
	const fields: { value: string; label: string; kind: Comparison['kind'] }[] = []
	function add(path: string, type: string | undefined) {
		const kind = type === 'integer' ? 'number' : type
		if (kind !== 'number' && kind !== 'string' && kind !== 'boolean') return
		if (!fieldPath.test(path)) return
		const label = directInputSource(path, summaries) ?? path
		fields.push({ value: path, label, kind })
	}
	for (const [key, property] of Object.entries(properties)) add(`flow_input.${key}`, property.type)
	for (const [id, result] of Object.entries(results)) {
		if (!result || typeof result !== 'object' || Array.isArray(result)) continue
		for (const [key, value] of Object.entries(result)) add(`results.${id}.${key}`, typeof value)
	}
	// A saved condition is still editable before the first test supplies the step's output.
	if (current?.path.startsWith('results.') && !fields.some((item) => item.value === current.path)) {
		add(current.path, current.kind)
	}
	return fields
}
