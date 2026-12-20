import { convert } from '@redocly/json-to-json-schema'
import { coerceArgsToSchema } from '$lib/components/job_args'
import type { Schema, SchemaProperty } from '$lib/common'
import { fieldType } from '$lib/components/schema/inputField'
import { argsToJsonPayload } from '$lib/schema'

type Inputs = Record<string, any>

export function matchingValues(schema: Partial<Schema>, example: Inputs) {
	const { args, clearedKeys, undeclaredKeys } = coerceArgsToSchema(example, schema)
	const locked = Object.keys(example).filter((name) => schema.properties?.[name]?.disabled)
	const values = Object.fromEntries(
		Object.entries(args).filter(
			([name]) => Object.hasOwn(example, name) && !schema.properties?.[name]?.disabled
		)
	)
	return { values, clearedKeys, undeclaredKeys, locked }
}

// Keep a container with a protected child in the form. Replacing an array as JSON could
// otherwise put a redacted value back on the wrong element after a reorder.
function protectedField(field?: Partial<SchemaProperty>): boolean {
	return (
		!!field &&
		(!!field.disabled ||
			!!field.password ||
			!!field.oneOf?.some(protectedField) ||
			Object.values(field.properties ?? {}).some(protectedField) ||
			protectedField(field.items))
	)
}

export function testValuesJson(schema: Partial<Schema>, args: Inputs) {
	const fields = Object.entries(schema.properties ?? {})
	const locked = fields.filter(([, field]) => protectedField(field)).map(([key]) => key)
	const properties = Object.fromEntries(fields.filter(([key]) => !locked.includes(key)))
	const editable = Object.fromEntries(
		Object.entries(args).filter(([key]) => Object.hasOwn(properties, key))
	)
	const retained = Object.fromEntries(
		Object.entries(args).filter(([key]) => !Object.hasOwn(properties, key))
	)
	return {
		initialCode: argsToJsonPayload({ ...schema, properties } as Schema, editable),
		retained,
		locked
	}
}

function typeLabel(field: SchemaProperty) {
	const type = fieldType(field)
	return type === 'array' && field.items?.type ? `${field.items.type}[]` : type
}

type FieldChange = {
	id: string
	label: string
	addition: boolean
	before?: string
	after: string
	selected: boolean
}

export function importFields(
	schema: Partial<Schema>,
	source: Partial<Schema>,
	selection: Record<string, boolean> = {}
) {
	const changes: FieldChange[] = []
	function merge(base: Partial<Schema>, incoming: Partial<Schema>, path: string[]) {
		const properties: Schema['properties'] = Object.assign(Object.create(null), base.properties)
		const added: string[] = []
		const names = new Set([...(incoming.order ?? []), ...Object.keys(incoming.properties ?? {})])
		for (const name of names) {
			if (!incoming.properties || !Object.hasOwn(incoming.properties, name)) continue
			const field = incoming.properties[name]
			const old = Object.hasOwn(properties, name) ? properties[name] : undefined
			if (old?.disabled || !field?.type || field.type === 'null') continue
			const label = /^[\w-]+$/.test(name) ? name : JSON.stringify(name)
			const parts = [...path, label]
			if (
				old?.type === 'object' &&
				field.type === 'object' &&
				!old.format &&
				!old.oneOf &&
				field.properties
			) {
				properties[name] = { ...old, ...merge(old, field, parts) }
				continue
			}
			if (
				old?.items?.type === 'object' &&
				field.items?.type === 'object' &&
				field.items.properties
			) {
				properties[name] = {
					...old,
					items: { ...old.items, ...merge(old.items, field.items, [...path, label + '[]']) }
				}
				continue
			}
			const before = old && typeLabel(old)
			const after = typeLabel(field)
			if (
				old &&
				(before === after ||
					(before === 'number' && after === 'integer') ||
					(before === 'number[]' && after === 'integer[]') ||
					(field.type === 'array' && old.type === 'array' && !field.items?.type))
			)
				continue
			// A key containing a dot and a nested property must have separate checkboxes.
			const id = JSON.stringify(parts)
			const addition = !old && !path.length
			const selected = selection[id] ?? addition
			changes.push({ id, label: parts.join('.'), before, after, addition, selected })
			if (!selected) continue
			const next = { ...field }
			if (old) {
				// Type-specific defaults and validation do not transfer to a different type.
				for (const key of [
					'title',
					'description',
					'placeholder',
					'showExpr',
					'password',
					'nullable'
				] as const) {
					if (Object.hasOwn(old, key)) Object.assign(next, { [key]: old[key] })
				}
			} else added.push(name)
			properties[name] = next
		}
		if (!added.length) return { properties: { ...properties } }
		return {
			properties: { ...properties },
			order: [...(base.order ?? Object.keys(base.properties ?? {})), ...added],
			required: [
				...(base.required ?? []),
				...(incoming.required ?? []).filter((key) => added.includes(key))
			]
		}
	}
	const next = { type: 'object', ...schema, ...merge(schema, source, []) }
	const added = Object.keys(next.properties).filter(
		(key) => !Object.hasOwn(schema.properties ?? {}, key)
	)
	return { added, next, changes }
}

export function newFieldTestValues(
	{ added, next }: ReturnType<typeof importFields>,
	example: Inputs,
	current: Inputs
) {
	const properties = Object.fromEntries(
		added
			.filter((key) => !Object.hasOwn(current, key) && !protectedField(next.properties[key]))
			.map((key) => [key, next.properties[key]])
	)
	const { values } = matchingValues({ properties }, example)
	return Object.keys(values).length ? values : undefined
}

export function fieldsFromExample(example: Inputs): Partial<Schema> {
	// A single string that looks like an email or a UUID doesn't establish a validation rule.
	const properties = Object.fromEntries(
		Object.entries(example).map(([name, value]) => [
			name,
			typeof value === 'string'
				? { type: 'string' }
				: value === null
					? { type: 'string', nullable: true }
					: convert(value)
		])
	)
	return { properties }
}
