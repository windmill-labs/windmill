import type { Schema, SchemaProperty } from '$lib/common'
import { isObject, setInputCat } from '$lib/utils'
import { computeShow } from '$lib/utils/quickjsEval.svelte'
import { implicitInputValue, inputError } from '$lib/components/schema/inputValidation'
import { inputOrder } from '$lib/components/runs/inputFields'

export type InputProblem = { name?: string; message: string }

type FormSchema = Partial<Pick<Schema, 'properties' | 'required' | 'order'>>

export function inputProblemMessage(
	schema: FormSchema | undefined,
	{ name, message }: InputProblem
) {
	if (!name) return message
	const label = schema?.properties?.[name]?.title?.trim() || name
	return message === 'Required' ? `“${label}” is required.` : `${label} — ${message}`
}

// A cleared field must stay in the draft to prevent its default from being reapplied.
// Only omit it from the preview, never from a run's received inputs.
export function draftInputValues(schema: FormSchema | undefined, args: Record<string, unknown>) {
	const values = { ...args }
	for (const name of schema?.required ?? []) {
		if (!schema?.properties?.[name]?.nullable && (values[name] == null || values[name] === '')) {
			delete values[name]
		}
	}
	return Object.keys(values).length ? values : undefined
}

// A test can start before the form has mounted. Apply its defaults and visibility rules to
// the same values we validate and send, without turning an explicit clear back into a default.
export function prepareFlowTestInputs(
	schema: FormSchema,
	args: Record<string, any>
): InputProblem | 'pending' | undefined {
	const properties = schema.properties ?? {}
	const fields = [...new Set(inputOrder(schema))].filter((name) => Object.hasOwn(properties, name))
	const required = new Set(schema.required)
	for (const name of fields) {
		const prop = properties[name]
		if (Object.hasOwn(args, name)) continue
		const value = prop.default ?? implicitInputValue(category(prop), required.has(name), prop)
		if (value !== undefined) args[name] = value
	}
	for (const name of fields) {
		const prop = properties[name]
		if (prop.showExpr) {
			const show = computeShow(prop.showExpr, args)
			if (show === undefined) return 'pending'
			if (!show) {
				delete args[name]
				continue
			}
		}
		const value = args[name]
		const error = inputError(value, category(prop), required.has(name), prop)
		if (error) return { name, message: error }
		if (required.has(name) && !prop.nullable && value == null) return { name, message: 'Required' }
		if (prop.properties && isObject(value)) {
			const nested = prepareFlowTestInputs(prop, value)
			if (nested === 'pending') return nested
			if (nested) return { name, message: inputProblemMessage(prop, nested) }
		}
	}
}

function category(prop: SchemaProperty) {
	return setInputCat(prop.type, prop.format, prop.items?.type, prop.enum, prop.contentEncoding)
}
