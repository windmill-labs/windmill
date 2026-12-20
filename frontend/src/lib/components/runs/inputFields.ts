import type { Schema, SchemaProperty } from '$lib/common'
import { isSecretProp, mapArgLeaves } from '../job_args'

export type InputSchema = Partial<Pick<Schema, 'order' | 'properties'>>

// Missing or withheld arguments aren't proof that a run received nothing.
export function receivedNoInputs(args: unknown): boolean {
	return (
		args != null && typeof args === 'object' && !Array.isArray(args) && !Object.keys(args).length
	)
}

// For previews without a snapshot the editor can still align matching keys
// with the open form. Only the order is a hint, never a label, unit or default.
export function inputOrder(schema?: InputSchema): string[] {
	return [
		...(Array.isArray(schema?.order) ? schema.order : []),
		...Object.keys(schema?.properties ?? {})
	]
}

export function safeInputs(args: Record<string, unknown>, schema: InputSchema | undefined) {
	if (!schema?.properties) return args
	return mapArgLeaves(args, schema, isSecretProp, (value) => {
		if (value == null || value === '') return value
		return typeof value === 'string' && /^\$(res|var|jsonvar):/.test(value) ? value : '<hidden>'
	})
}

// A run may have received extra keys or omitted fields. The schema describes the
// recorded values, it must never contribute defaults or re-evaluate visibility rules.
export function inputFields(args: Record<string, unknown>, schema?: InputSchema) {
	const properties = schema?.properties ?? {}
	const order = new Set([
		...inputOrder(schema),
		...Object.keys(args).sort((a, b) => a.localeCompare(b))
	])
	const labels = new Map<string, number>()
	const fields = [...order]
		.filter((key) => Object.hasOwn(args, key))
		.map((key) => {
			const property: SchemaProperty | undefined = Object.hasOwn(properties, key)
				? properties[key]
				: undefined
			const label = (typeof property?.title === 'string' && property.title.trim()) || key
			labels.set(label, (labels.get(label) ?? 0) + 1)
			return { key, value: args[key], property, label }
		})
	for (const field of fields) {
		if (field.label !== field.key && labels.get(field.label)! > 1) {
			field.label += ` (${field.key})`
		}
	}
	return fields
}

const SENSITIVE_KEY = /pass|secret|token|key|cred|auth|private|cookie|session|signature/i

export function isSensitiveLabel(label: string): boolean {
	return (
		SENSITIVE_KEY.test(label) ||
		/\bpin\b|(?:^|_)pin(?:_|$)|ssn|card|iban|account|salary|otp|verification.?code/i.test(label)
	)
}

// Small flat objects read better inline than as "2 fields". Anything that could
// carry a credential or a reference keeps the default rendering.
export function inlineObject(
	value: unknown,
	property?: SchemaProperty,
	key = ''
): [string, string | number | boolean][] | undefined {
	if (!value || typeof value !== 'object' || Array.isArray(value)) return undefined
	const nested = Object.values(property?.properties ?? {}) as SchemaProperty[]
	if (
		SENSITIVE_KEY.test(key) ||
		isSecretProp(property) ||
		property?.format?.startsWith('resource') ||
		nested.some(isSecretProp)
	)
		return undefined
	const entries = Object.entries(value)
	if (entries.length === 0 || entries.length > 4) return undefined
	let length = 0
	for (const [k, v] of entries) {
		if (SENSITIVE_KEY.test(k)) return undefined
		if (typeof v === 'string') {
			if (!v.trim() || v.length > 40 || v.includes('<hidden>') || /\$(res|var|jsonvar):/.test(v))
				return undefined
		} else if (typeof v !== 'number' && typeof v !== 'boolean') return undefined
		length += k.length + String(v).length
	}
	return length <= 80 ? (entries as [string, string | number | boolean][]) : undefined
}
