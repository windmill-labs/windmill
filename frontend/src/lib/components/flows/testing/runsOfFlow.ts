import type { FlowModule, Job } from '$lib/gen'
import { collectFlowNodes, type FlowModuleTree } from '../flowTree'

/** The top-level steps of the flow a run used, which is all that telling a run of the flow takes. */
export type RunSteps = { id: string; type: FlowModule['value']['type'] }[]

export function topLevelSteps(ran: FlowModuleTree | undefined): RunSteps | undefined {
	const modules = ran?.modules
	if (!modules) return
	const end = modules.at(-1)
	const prior = modules.at(-2)
	const virtual =
		(prior?.sleep || prior?.suspend) && end?.value.type === 'identity' && end.id === `${prior.id}-v`
	return (virtual ? modules.slice(0, -1) : modules).map((m) => ({ id: m.id, type: m.value.type }))
}

// Outside the tab that started a test, its definition can prove where it ends, but
// cannot tell a partial test from one run before the draft gained another step.
export function shorterPreviewEnd(
	kind: Job['job_kind'],
	ran: RunSteps | undefined,
	draft: FlowModuleTree
) {
	const steps = draft.modules
	if (kind !== 'flowpreview' || !ran?.length || !steps || ran.length >= steps.length) return
	if (ran.every(({ id, type }, i) => steps[i].id === id && steps[i].value.type === type))
		return ran.at(-1)?.id
}

// ModuleTest gives workspace scripts their own path and hash. The preview has no step id,
// so two steps calling the same script cannot safely share one of their test results.
export function scriptSteps(steps: Iterable<FlowModule>) {
	const byPath = new Map<string, { id: string; hash?: string } | undefined>()
	for (const { id, value } of steps) {
		if (value.type !== 'script' || !value.path) continue
		byPath.set(value.path, byPath.has(value.path) ? undefined : { id, hash: value.hash })
	}
	return byPath
}

export function previewStep(
	flowPath: string,
	job: Pick<Job, 'script_path' | 'script_hash'>,
	scripts: ReturnType<typeof scriptSteps>
): string | undefined {
	const path = job.script_path
	if (!flowPath || !path) return
	if (job.script_hash) {
		const step = scripts.get(path)
		return step && (!step.hash || step.hash === job.script_hash) ? step.id : undefined
	}
	const slash = path.lastIndexOf('/')
	if (slash < 0 || path.slice(0, slash) !== flowPath) return
	return path.slice(slash + 1) || undefined
}

// An id can be reused after a step is deleted or switched to a different script.
export function matchesStepTest(
	mod: FlowModule | null,
	job: Pick<Job, 'job_kind' | 'script_hash' | 'script_path'>,
	subflow?: string
): boolean {
	const value = mod?.value
	if (job.job_kind === 'flow')
		return (
			!!subflow && value?.type === 'flow' && value.path === subflow && job.script_path === subflow
		)
	if (job.job_kind === 'flowpreview')
		return value?.type === 'aiagent' || value?.type === 'aidecision'
	if (job.job_kind !== 'preview') return false
	if (value?.type === 'script') {
		return value.path === job.script_path && (!value.hash || value.hash === job.script_hash)
	}
	return value?.type === 'rawscript' && !job.script_hash
}

// Only AI steps use a one-step flow for their standalone tests. A single script in a
// flow preview may be the body of a loop tested for one iteration.
export function singleAiStep(ran: RunSteps | undefined): string | undefined {
	if (ran?.length !== 1) return
	const [step] = ran
	return step.type === 'aiagent' || step.type === 'aidecision' ? step.id : undefined
}

/**
 * Tells the runs of a flow from the tests of one of its parts, for the flow as it is now.
 *
 * Both are stored under the flow's path with the same kind: an iteration of a loop is a run of
 * the loop's body, and an AI step tested alone is a run of that one step. Nothing on a run says
 * which it is, so the steps it ran are compared with the flow's.
 */
export function runOfFlowTest(flow: FlowModuleTree) {
	const topLevel = (flow.modules ?? []).map((module) => module.id)
	const nested = new Set(
		collectFlowNodes({ modules: flow.modules })
			.filter(({ location }) => location.type !== 'root')
			.map(({ module }) => module.id)
	)
	return (kind: Job['job_kind'], ran: RunSteps | undefined) => {
		// Deployed runs keep their original structure even if those steps have since moved.
		if (kind !== 'flowpreview') return true
		// A run is never hidden on a guess: one whose steps are unknown stays.
		if (!ran || ran.length === 0) return true
		if (ran.every((step) => nested.has(step.id))) return false
		const aiStep = singleAiStep(ran)
		return aiStep === undefined || !topLevel.some((id) => id !== aiStep)
	}
}
