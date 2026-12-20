import { tableSize, type TableSize } from '../table/tableShape'
import type { SchemaProperty } from '$lib/common'
import { isSecretProp, isWindmillTooBigObject } from '$lib/components/job_args'
import {
	inlineObject,
	isSensitiveLabel,
	receivedNoInputs,
	type InputSchema
} from '$lib/components/runs/inputFields'
import {
	withoutInternalArgs,
	type FlowTestSession
} from '$lib/components/flows/testing/flowTestSession.svelte'
import type { FlowModule, Job } from '$lib/gen'
import type { GraphModuleState } from './model'

export function currentFlowPreview(
	job?: Job,
	session?: FlowTestSession
): ResultPreview | undefined {
	if (job?.type !== 'CompletedJob' || !job.success || job.is_skipped || job.canceled) return
	if (!session) return resultPreview(job.result)
	if (!session.formMatchesRun || !session.editedSteps) return
	const { changed, added, settings } = session.editedSteps
	if (
		changed.size ||
		added.size ||
		settings.length ||
		session.startedAtStep ||
		session.testedThrough(job.id)
	)
		return
	return resultPreview(job.result)
}

export function currentInputLabel(job?: Job, session?: FlowTestSession): string | undefined {
	if (!job || !session?.formMatchesRun) return
	return runInputLabel(job.args, session.inputSchemas.get(job.id))
}

export function recordedInputLabel(job?: Job): string {
	return receivedNoInputs(job?.args) ? 'No inputs' : 'Flow inputs'
}

/** A flow's input names in the order its form shows them. */
export function schemaInputNames(schema?: InputSchema): string[] {
	const keys = Object.keys(schema?.properties ?? {})
	const order = schema?.order?.filter((k) => keys.includes(k)) ?? []
	return [...order, ...keys.filter((k) => !order.includes(k))]
}

/** The names of the inputs a run received. Undefined when its arguments are not at hand. */
export function runInputNames(job?: Job): string[] | undefined {
	const args = job?.args
	if (!args || typeof args !== 'object' || Array.isArray(args) || isWindmillTooBigObject(args))
		return
	return Object.keys(withoutInternalArgs(args))
}

export function inputCountLabel(fields: number): string {
	if (!fields) return 'No inputs'
	return fields === 1 ? '1 input' : `${fields} inputs`
}

export function draftInputLabel(schema?: InputSchema): string {
	const fields = Object.entries(schema?.properties ?? {})
	if (fields.length === 1) {
		const [key, field] = fields[0]
		const label = (field?.title?.trim() || key).replace(/\s+/g, ' ')
		if (
			label.length <= 20 &&
			!isSensitiveLabel(key) &&
			!isSensitiveLabel(label) &&
			!isSecretProp(field) &&
			!field?.format?.startsWith('resource')
		)
			return `Input · ${label}`
	}
	return inputCountLabel(fields.length)
}

function shortNumber(value: unknown): string | undefined {
	if (typeof value === 'boolean') return value ? 'true' : 'false'
	if (typeof value !== 'number' || !Number.isFinite(value)) return undefined
	const text = String(value)
	return text.length <= 12 ? text : undefined
}

/**
 * The single input of a run, as "Title · value", when it is a number or a boolean the run's own
 * schema (recorded when it started) declares and marks as not secret. Undefined otherwise: no
 * snapshot, several inputs, a string, a secret, or a name that looks sensitive.
 */
export function runInputLabel(
	args: Record<string, unknown> | undefined,
	schema: InputSchema | undefined
): string | undefined {
	if (!args || !schema?.properties || isWindmillTooBigObject(args)) return
	const fields = Object.keys(schema.properties)
	const keys = Object.keys(withoutInternalArgs(args))
	if (fields.length !== 1 || keys.length !== 1 || fields[0] !== keys[0]) return
	const key = keys[0]
	const property: SchemaProperty | undefined = schema.properties[key]
	if (!property || isSecretProp(property) || property.format?.startsWith('resource')) return
	if (!['number', 'integer', 'boolean'].includes(property.type ?? '')) return
	const title = (property.title?.trim() || key).replace(/\s+/g, ' ')
	if (title.length > 32 || isSensitiveLabel(key) || isSensitiveLabel(title)) return
	const value = shortNumber(args[key])
	return value === undefined ? undefined : `${title} · ${value}`
}

/**
 * A flow result short and plain enough to stand for it on the Result node: a number, a boolean,
 * or a few words. Anything that could be an identifier, a token or a reference is left out.
 */
export function resultValueLabel(result: unknown): string | undefined {
	const scalar = shortNumber(result)
	if (scalar !== undefined) return scalar
	if (typeof result !== 'string') return
	const text = result.trim()
	if (!text || text.length > 28 || /[\n\r\t]/.test(text)) return
	if (isSensitiveLabel(text) || /<hidden>|\$(res|var|jsonvar):|https?:|@/.test(text)) return
	// Words only: letters, digits, spaces and light punctuation, with no long unbroken run that
	// mixes letters and digits, which is how ids and keys look.
	if (!/^[\p{L}\p{N} .,:;!?'’“”"()\-]+$/u.test(text)) return
	if (text.split(/\s+/).some((word) => word.length > 16 || (word.length > 8 && /\d/.test(word))))
		return
	return text
}

export type ResultPreview =
	| string
	| TableSize
	| { kind: 'object'; count: number; fields?: [string, string][] }
	| { kind: 'list'; count: number }
	| { kind: 'scalar'; type: 'text' | 'number' | 'boolean' | 'nothing' }

/** What a result is, with none of its values: drawn under every step of a run, on screens that
 * may be shared, where a value could be private. */
export function resultShape(value: unknown): ResultPreview | undefined {
	if (value === undefined || value === null) return { kind: 'scalar', type: 'nothing' }
	if (typeof value === 'string') return { kind: 'scalar', type: 'text' }
	if (typeof value === 'number' || typeof value === 'bigint')
		return { kind: 'scalar', type: 'number' }
	if (typeof value === 'boolean') return { kind: 'scalar', type: 'boolean' }
	if (typeof value !== 'object') return
	if (!Array.isArray(value) && isWindmillTooBigObject(value)) return
	const table = tableSize(value)
	if (table) return table
	if (Array.isArray(value)) return { kind: 'list', count: value.length }
	return { kind: 'object', count: Object.keys(value).length }
}

// Only surface short scalar fields as a set. If any one looks sensitive, show the shape alone.
export function resultPreview(value: unknown): ResultPreview | undefined {
	if (value === null) return 'No value'
	if (typeof value !== 'object') return resultValueLabel(value)
	if (!Array.isArray(value) && isWindmillTooBigObject(value)) return
	const table = tableSize(value)
	if (table) return table
	if (Array.isArray(value)) return { kind: 'list', count: value.length }

	const count = Object.keys(value).length
	const summary = { kind: 'object' as const, count }
	const fields = count <= 4 ? inlineObject(value) : undefined
	if (!fields) return summary
	const pairs: [string, string][] = []
	for (const [key, val] of fields) {
		const label = resultValueLabel(val)
		if (
			!label ||
			key.length + label.length > (count === 1 ? 24 : 13) ||
			isSensitiveLabel(key) ||
			!/^[\p{L}][\p{L}\p{N} _-]{0,20}$/u.test(key)
		)
			return summary
		pairs.push([key, label])
	}
	return { ...summary, fields: pairs }
}

/** `shape`: the result's kind and size only, as `resultShape`. */
export function recordedStepPreview(
	mod: FlowModule,
	state?: GraphModuleState,
	compact = false,
	shape = false
): ResultPreview | undefined {
	// A loop container carries the selected iteration's job, not the output of the loop.
	if (['branchone', 'branchall', 'forloopflow', 'whileloopflow'].includes(mod.value.type)) return
	if (!state?.job_id || state.type !== 'Success' || state.skipped || state.job_kind === 'identity')
		return
	if (shape) return resultShape(state.result)
	const preview = resultPreview(state.result)
	if (compact && typeof preview === 'object' && preview.kind === 'object')
		return { kind: 'object', count: preview.count }
	return preview
}
