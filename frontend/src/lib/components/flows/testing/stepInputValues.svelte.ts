import { deepEqual } from 'fast-equals'
import type { FlowModule, InputTransform, Job } from '$lib/gen'
import type { GraphModuleState } from '$lib/components/graph'
import type { PickableProperties } from '../previousResults'
import { evaluateStepInput } from '../utils.svelte'
import type { StepsInputArgs } from '../stepsInputArgs.svelte'
import type { FlowTestSession } from './flowTestSession.svelte'
import { runLabel, runTitle } from './runLabel'
import { selectedIterationLabel } from './iterationRun'
import { findModuleInFlow } from '../flowTree'
import { usedPinnedResult } from '../flowMock'

/** What the open step is to the run on screen, which words its absence from that run. */
export type StepPanelKind = 'step' | 'tool' | 'failure'

/** Where the open step stands in the run on screen. */
export type StepRunPhase =
	| 'no-session'
	| 'no-run'
	| 'loading'
	| 'not-reached'
	| 'did-not-run'
	| 'skipped'
	| 'returned-pin'
	| 'added'
	| 'too-large'
	| 'ran'

function isTooLarge(args: unknown): boolean {
	return (
		args != null &&
		typeof args === 'object' &&
		deepEqual(Object.keys(args), ['reason']) &&
		(args as { reason?: unknown }).reason === 'WINDMILL_TOO_BIG'
	)
}

export function stepRunPhase(
	session: FlowTestSession | undefined,
	stepId: string,
	ran: GraphModuleState | undefined
): StepRunPhase {
	if (!session) return 'no-session'
	const job = session.resultsRun
	if (!job) return session.runId ? 'loading' : 'no-run'
	if (!ran || ran.type === 'WaitingForPriorSteps') {
		// The run a step test closed is only where the steps' results come from.
		if (!session.runId) return 'no-run'
		if (session.editedSteps?.added.has(stepId)) return 'added'
		return job.type === 'CompletedJob' ? 'did-not-run' : 'not-reached'
	}
	if (ran.skipped) return 'skipped'
	if (
		ran.job_kind === 'identity' &&
		job.raw_flow &&
		usedPinnedResult(findModuleInFlow(job.raw_flow, stepId)?.mock, ran)
	)
		return 'returned-pin'
	if (isTooLarge(ran.args)) return 'too-large'
	return 'ran'
}

/** Why the run on screen holds nothing for the step, in a sentence. Nothing to say for a step that ran. */
export function stepRunNote(phase: StepRunPhase, kind: StepPanelKind): string | undefined {
	switch (phase) {
		case 'not-reached':
			return kind === 'tool'
				? 'The agent has not called this tool in this run yet.'
				: kind === 'failure'
					? 'The error handler runs only if this run fails.'
					: 'This run has not reached this step yet.'
		case 'did-not-run':
			return kind === 'tool'
				? 'The agent did not call this tool in this run.'
				: kind === 'failure'
					? 'The error handler did not run: this run did not fail.'
					: 'This step did not run in this run.'
		case 'skipped':
			return 'This step was skipped in this run.'
		case 'added':
			return 'This step did not exist when this run started.'
		default:
			return undefined
	}
}

/**
 * The name of the run on screen as a tag. Inside a loop it also says which iteration is shown,
 * since the run holds one state per step, the selected iteration's.
 */
export function stepRunTag(
	session: FlowTestSession | undefined,
	loopId: string | undefined
): { label: string; title: string; iteration?: string; kept?: boolean } | undefined {
	const job = session?.resultsRun
	if (!session || !job) return undefined
	const label = runLabel(job)
	const loop = loopId ? session.moduleStates[loopId] : undefined
	const chosen = selectedIterationLabel(loop)
	if (loop && chosen) {
		const { index, label: iteration } = chosen
		if (
			(loopId && session.keptSteps.has(loopId)) ||
			session.resumed?.kept.has(loop.flow_jobs?.[index] ?? '')
		) {
			const source = session.sourceRun?.label
			return {
				label: `Kept · #${index + 1}`,
				kept: true,
				title: `${iteration} · Kept from ${source ? `run ${source}` : 'an earlier run'}`,
				iteration
			}
		}
		return {
			label: `${label} · #${index + 1}`,
			title: `${iteration} · ${runTitle(job)}`,
			iteration
		}
	}
	return { label, title: runTitle(job) }
}

/** One input of the open step, as its two lines read. */
export type StepInputValue = {
	/** What the input received in the run on screen. Absent when it received nothing there, and
	 * for a static input whose field still holds that value. */
	received?: { value: unknown }
	/** What a test of the step alone would send now, when that is worth a line: a value, or the
	 * reason there is none to show. `blocks`: that reason keeps such a test from starting. */
	now?: { value: unknown; title?: string } | { note: string; blocks?: boolean }
	/** The value a test sends was typed by hand. */
	typed: boolean
	/** Not to be printed. */
	secret: boolean
	/** A value can be typed for tests of the step alone. */
	canType: boolean
}

// A run records values as JSON, which has no `undefined`.
function asRecorded(value: unknown): unknown {
	if (value === undefined) return null
	try {
		return JSON.parse(JSON.stringify(value)) ?? null
	} catch {
		return value
	}
}

function sameValue(a: unknown, b: unknown): boolean {
	return deepEqual(asRecorded(a), asRecorded(b))
}

const CALLS_VARIABLE = /\bvariable\s*\(/

export type StepInputChange =
	| {
			name: string
			tested: number
			current: number
			override: boolean
	  }
	| 'multiple'

function plainNumber(property: Record<string, any> | undefined): boolean {
	return (
		(property?.type === 'number' || property?.type === 'integer') &&
		!property.password &&
		!property.disabled &&
		!property.format &&
		!property.oneOf
	)
}

export type StepInputValuesDeps = {
	/** Undefined outside a flow editor, where there is no run to read from. */
	session: FlowTestSession | undefined
	stepsInputArgs: StepsInputArgs | undefined
	/** The open step. */
	mod: () => FlowModule
	kind: () => StepPanelKind
	/** Its state in the run on screen. */
	ran: () => GraphModuleState | undefined
	schema: () => { properties?: Record<string, any>; required?: string[] } | undefined
	/** What a test of the step alone evaluates its expressions on. */
	pickableProperties: () => PickableProperties | undefined
	/** The nearest loop around the step. */
	loopId: () => string | undefined
	/** Whether the user may test the step, and so type values for its tests. */
	canType: () => boolean
	workspace: () => string | undefined
	/** How a sentence names another step of the flow. */
	stepName: (id: string) => string
}

/**
 * The values of the open step's inputs: what each received in the run on screen, and what a test
 * of the step alone would send now. The second is computed in the browser on the data a step test
 * reads, so it can only say "computed when the step runs" for what the browser cannot evaluate.
 */
export class StepInputValues {
	#deps: StepInputValuesDeps

	phase = $derived.by(() => stepRunPhase(this.#deps.session, this.#deps.mod().id, this.#deps.ran()))

	/** Said once above the inputs when the run on screen gave them no value. */
	stateText = $derived.by((): string | undefined => {
		switch (this.phase) {
			case 'returned-pin':
				return 'In this run the step returned its pin and received no input.'
			case 'too-large':
				return 'These inputs are too large to show here. Open the step result to see the inputs received.'
			default:
				return stepRunNote(this.phase, this.#deps.kind())
		}
	})

	tag = $derived.by(() => stepRunTag(this.#deps.session, this.#deps.loopId()))

	/** The first input that reads the result of an earlier step without one, unless typed over: a
	 * test of the step alone cannot start before that step runs. */
	firstWaitingInput = $derived.by((): string | undefined => {
		for (const argName of Object.keys(this.#deps.schema()?.properties ?? {})) {
			const transform = this.#transform(argName)
			if (
				transform?.type !== 'javascript' ||
				this.#deps.stepsInputArgs?.isArgManuallySet(this.stepId, argName) ||
				this.#deps.session?.loopInputProblem(this.stepId, transform.expr ?? '')
			)
				continue
			if (this.#evaluate(argName).waitsFor) return argName
		}
	})

	constructor(deps: StepInputValuesDeps) {
		this.#deps = deps
	}

	get stepId(): string {
		return this.#deps.mod().id
	}

	/** The last test of the step could not start: the reasons under its inputs stand out. */
	get blocked(): boolean {
		return this.#deps.session?.blockedStep === this.stepId
	}

	get workspace(): string | undefined {
		return this.#deps.workspace()
	}

	get isAgent(): boolean {
		return this.#deps.mod().value.type === 'aiagent'
	}

	property(argName: string): Record<string, any> | undefined {
		return this.#deps.schema()?.properties?.[argName]
	}

	required(argName: string): boolean {
		return this.#deps.schema()?.required?.includes(argName) ?? false
	}

	typedValue(argName: string): unknown {
		return this.#deps.stepsInputArgs?.getStepInputArgs(this.stepId, argName)
	}

	setTypedValue(argName: string, value: unknown): void {
		this.#deps.stepsInputArgs?.setStepInputArgs(this.stepId, argName, value)
	}

	/** Starts from what a test would send, so that the field opens on it and the input counts as
	 * typed only once that value is changed. Also how a typed value is removed. */
	resetTypedValue(argName: string): void {
		this.#deps.stepsInputArgs?.setEvaluatedStepArg(
			this.stepId,
			argName,
			this.#evaluate(argName).value
		)
	}

	/** Opens a typed value. When a test cannot compute the input, it opens on what the run on
	 * screen received, already typed: a test has nothing else to send. */
	startTypedValue(argName: string): void {
		this.resetTypedValue(argName)
		const received = this.input(argName).received
		if (received && this.#evaluate(argName).problem) this.setTypedValue(argName, received.value)
	}

	/** Historical inputs need their own schema. Never infer that a recorded value is safe
	 * to show from the current input alone. */
	changedInput(job: Job | undefined): StepInputChange | undefined {
		if (job?.type !== 'CompletedJob' || job.canceled || !job.args || isTooLarge(job.args)) return
		const { session, stepsInputArgs } = this.#deps
		const properties = session?.inputSchemas.get(job.id)?.properties
		if (!properties || !stepsInputArgs) return
		let change: StepInputChange | undefined
		for (const [name, property] of Object.entries(properties)) {
			if (!plainNumber(property) || !plainNumber(this.property(name))) continue
			const tested = job.args[name]
			if (typeof tested !== 'number' || !Number.isFinite(tested)) continue
			const transform = this.#transform(name)
			if (transform?.type === 'javascript' && CALLS_VARIABLE.test(transform.expr ?? '')) continue
			const override = stepsInputArgs.isArgManuallySet(this.stepId, name)
			const current = override ? this.typedValue(name) : this.#sourceNumber(transform)
			if (typeof current !== 'number' || !Number.isFinite(current) || tested === current) continue
			if (change) return 'multiple'
			change = { name, tested, current, override }
		}
		return change
	}

	// Opening a result must not execute an expression or load a loop's aggregate.
	#sourceNumber(transform: InputTransform | undefined): unknown {
		if (transform?.type === 'static') return transform.value
		if (transform?.type !== 'javascript') return
		const expr = transform.expr?.trim() ?? ''
		const match = /^results\.([A-Za-z_$][\w$]*)\??\.([A-Za-z_$][\w$]*)$/.exec(expr)
		if (!match || this.#deps.session?.loopInputProblem(this.stepId, expr)) return
		const results = this.#deps.pickableProperties()?.priorIds
		if (!results || !Object.hasOwn(results, match[1])) return
		const source = results[match[1]]
		if (source && typeof source === 'object' && Object.hasOwn(source, match[2]))
			return source[match[2]]
	}

	/** Only fetch an aggregate loop result when an input that reads it is on screen. */
	prepareInput(argName: string) {
		const transform = this.#transform(argName)
		if (
			transform?.type !== 'javascript' ||
			this.#deps.stepsInputArgs?.isArgManuallySet(this.stepId, argName)
		)
			return
		this.#deps.session?.loopInputProblem(this.stepId, transform.expr ?? '', true)
	}

	input(argName: string): StepInputValue {
		const transform = this.#transform(argName)
		const typed = this.#deps.stepsInputArgs?.isArgManuallySet(this.stepId, argName) ?? false
		const secret =
			this.property(argName)?.password === true ||
			(transform?.type === 'javascript' && CALLS_VARIABLE.test(transform.expr ?? ''))
		const args = this.phase === 'ran' ? this.#deps.ran()?.args : undefined
		const received =
			args != null && typeof args === 'object' && Object.hasOwn(args, argName)
				? { value: args[argName] as unknown }
				: undefined
		const canType =
			this.#deps.canType() && this.#deps.stepsInputArgs != undefined && !!this.property(argName)

		if (typed) {
			return { received, now: { value: this.typedValue(argName) }, typed, secret, canType }
		}
		if (!transform || transform.type === 'static') {
			// The field is the value: only a value the run received and the field no longer holds
			// is worth a line.
			const edited = received && !sameValue(received.value, transform?.value)
			return { received: edited ? received : undefined, typed, secret, canType }
		}
		if (transform.type === 'ai') {
			return {
				received,
				now: { note: 'Filled by the agent. Type a value to test this tool alone.' },
				typed,
				secret,
				canType
			}
		}
		const issue = this.#deps.session?.loopInputProblem(this.stepId, transform.expr ?? '')
		if (issue) return { received, now: { note: issue, blocks: true }, typed, secret, canType }
		const computed = this.#evaluate(argName)
		if (computed.problem) {
			const note = computed.waitsFor
				? `Needs ${this.#deps.stepName(computed.waitsFor)} to run first`
				: computed.problem
			return { received, now: { note, blocks: true }, typed, secret, canType }
		}
		const differs = !received || !sameValue(received.value, computed.value)
		const now = differs ? { value: computed.value } : undefined
		return { received, now, typed, secret, canType }
	}

	#transform(argName: string): InputTransform | undefined {
		const value = this.#deps.mod().value as { input_transforms?: Record<string, InputTransform> }
		return value.input_transforms?.[argName]
	}

	#evaluate(argName: string) {
		return evaluateStepInput(argName, this.#deps.mod(), this.#deps.pickableProperties())
	}
}
