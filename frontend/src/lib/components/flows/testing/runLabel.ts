import { displayDate } from '$lib/utils'
import { isWindmillTooBigObject } from '$lib/components/job_args'
import {
	inputFields,
	isSensitiveLabel,
	safeInputs,
	type InputSchema
} from '$lib/components/runs/inputFields'
import { triggerDisplayNamesMap } from '$lib/components/triggers/utils'
import { withoutInternalArgs } from './flowTestSession.svelte'

type RunTimes = { started_at?: string; created_at?: string }
type StartedRun = { job_kind?: string; trigger_kind?: string; schedule_path?: string }
type NamedRun = RunTimes & StartedRun & { created_by?: string }

/** A test run is started from the editor; a deployed run is a run of the deployed flow. */
export type RunKind = 'test' | 'deployed'

export function runKind(run: { job_kind?: string }): RunKind {
	return run.job_kind === 'flow' ? 'deployed' : 'test'
}

/** How a deployed run was started, in a word or two, when the job tells it. */
export function runTrigger(run: StartedRun): string | undefined {
	if (runKind(run) !== 'deployed') return undefined
	const kind = run.trigger_kind ?? (run.schedule_path ? 'schedule' : undefined)
	if (!kind) return undefined
	if (kind === 'ui') return 'manual'
	const name: string = triggerDisplayNamesMap[kind as keyof typeof triggerDisplayNamesMap] ?? kind
	// Sentence case inside a label, acronyms kept: "Schedule" reads "schedule", "HTTP" stays.
	return /^[A-Z][a-z]/.test(name) ? name[0].toLowerCase() + name.slice(1) : name
}

/**
 * The name of a run everywhere in the flow editor: the time it started, with the day when that
 * day is not today. Runs have no number, and a relative time changes while it is read.
 */
export function runLabel(run: RunTimes, now: Date = new Date()): string {
	const at = run.started_at ?? run.created_at
	if (!at) return ''
	const sameDay = new Date(at).toDateString() === now.toDateString()
	return displayDate(at, true, !sameDay)
}

/** The tooltip of a run's name: its full date, whether it is a test or a deployed run, its author. */
export function runTitle(run: NamedRun): string {
	const at = run.started_at ?? run.created_at
	const kind = runKind(run) === 'deployed' ? 'Deployed run' : 'Test run'
	const trigger = runTrigger(run)
	const how = trigger ? `, started ${trigger === 'manual' ? 'manually' : `by ${trigger}`}` : ''
	const by = run.created_by ? ` by ${run.created_by}` : ''
	return `${kind} of ${displayDate(at, true, true)}${by}${how}`
}

export function shortValue(value: unknown): string {
	if (typeof value === 'string') return value.length > 28 ? value.slice(0, 27) + '…' : value
	if (Array.isArray(value)) return `[${value.length} item${value.length === 1 ? '' : 's'}]`
	if (value !== null && typeof value === 'object') return '{…}'
	return String(value)
}

/**
 * A run's inputs in one line, for a row that names the run. An input left empty is left out, so
 * that a form and the run started from it read the same.
 */
export function summarizeInputs(
	args: Record<string, any> | undefined,
	schema?: InputSchema
): string | undefined {
	if (args && isWindmillTooBigObject(args)) return 'Inputs too large to preview'
	const fields = inputFields(safeInputs(withoutInternalArgs(args), schema), schema).filter(
		({ value }) => value != null && value !== ''
	)
	if (!fields.length) return
	return fields
		.map(({ key, label, value }) => {
			const hidden =
				isSensitiveLabel(key) ||
				isSensitiveLabel(label) ||
				(typeof value === 'string' && /^\$(res|var|jsonvar):/.test(value))
			const name =
				label === key && /^[a-z][a-z0-9_]*$/.test(key)
					? (key.charAt(0).toUpperCase() + key.slice(1))
							.replaceAll('_', ' ')
							.replace(/\bid\b/gi, 'ID')
					: label
			return `${name}: ${hidden ? '<hidden>' : shortValue(value)}`
		})
		.join(' · ')
}

/** A saved input's default name: what it holds, so a list of them can be told apart. */
export function savedInputName(args: Record<string, any>, schema?: InputSchema): string {
	const summary = summarizeInputs(args, schema)
	if (!summary) return 'Saved ' + displayDate(new Date())
	return summary.length > 80 ? summary.slice(0, 79) + '…' : summary
}
