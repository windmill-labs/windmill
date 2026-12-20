import type { Schema, SchemaProperty } from '$lib/common'
import { deepEqual } from 'fast-equals'

export function focusInputField(form: HTMLElement | undefined, name?: string) {
	const field = form?.querySelector<HTMLElement>(
		name !== undefined ? `[data-input-name="${CSS.escape(name)}"]` : '[data-input-name]'
	)
	if (!field) return
	field.scrollIntoView({ block: 'nearest' })
	field
		.querySelector<HTMLElement>(
			'input:not([type="hidden"], .sr-only):enabled, textarea:enabled:not([aria-hidden="true"]), [role="textbox"], [role="combobox"], [contenteditable="true"]'
		)
		?.focus({ preventScroll: true })
	return field.contains(document.activeElement) ? field : undefined
}

export function fieldType(property: Record<string, any>) {
	if (property?.type !== 'object') return property?.type
	if (property.format === 'resource-s3_object') return 'S3'
	if (property.format?.startsWith('dynselect-')) return 'dynselect'
	if (property.format?.startsWith('dynmultiselect-')) return 'dynmultiselect'
	if (property.oneOf && property.oneOf.length >= 2) return 'oneOf'
	if (property.format?.startsWith('resource-')) return 'resource'
	return 'object'
}

export function propertyForType(type: string, name: string): SchemaProperty {
	switch (type) {
		case 'S3':
			return { type: 'object', format: 'resource-s3_object' }
		case 'resource':
			return { type: 'object', format: 'resource-' }
		case 'dynselect':
		case 'dynmultiselect':
			return { type: 'object', format: type + '-' + name.replace(/\s+/g, '_') }
		case 'array':
			return { type: 'array', items: { type: 'string' } }
		case 'oneOf':
			return {
				type: 'object',
				oneOf: [1, 2].map((n) => ({
					title: 'Option ' + n,
					type: 'object',
					properties: {
						label: { type: 'string', enum: ['Option ' + n] },
						property_1: { type: 'string' }
					},
					order: ['property_1']
				}))
			}
		default:
			return { type }
	}
}

// A rename keeps the position and the value someone typed. A type change drops
// incompatible test data, and an untouched default follows a change to the default.
export function saveInputField(
	schema: Schema,
	args: Record<string, any>,
	previous: string | undefined,
	name: string,
	property: SchemaProperty,
	required: boolean
) {
	const current = schema.properties ?? {}
	const old = previous === undefined ? undefined : current[previous]
	const properties = { ...current }
	const values = { ...args }
	let order = schema.order ?? Object.keys(current)
	if (previous !== undefined) {
		order = order.map((key) => (key === previous ? name : key))
		delete properties[previous]
		delete values[previous]
	} else {
		order = [...order, name]
	}
	const value = previous === undefined ? undefined : args[previous]
	if (
		old &&
		fieldType(old) === fieldType(property) &&
		value !== undefined &&
		!deepEqual(value, old.default)
	) {
		values[name] = value
	} else if (property.default !== undefined) {
		values[name] = structuredClone(property.default)
	}
	let keys = (schema.required ?? []).map((key) => (key === previous ? name : key))
	if (required && !keys.includes(name)) keys.push(name)
	if (!required) keys = keys.filter((key) => key !== name)
	return {
		schema: { ...schema, order, properties: { ...properties, [name]: property }, required: keys },
		args: values
	}
}
