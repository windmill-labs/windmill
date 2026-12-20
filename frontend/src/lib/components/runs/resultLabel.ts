import type { Job } from '$lib/gen'
import { isFlowPreview } from '$lib/utils'

export type ResultScope = 'Flow' | 'Partial flow' | 'Step' | 'Iteration' | 'Branch' | 'Subflow' | 'Tool'

export function resultLabel(scope: ResultScope, state?: string): string {
	if (state === 'Canceled') return `${scope} canceled`
	if (state === 'Failure') return `${scope} error`
	return `${scope} result`
}

export function jobScope(job: Job): ResultScope | undefined {
	// A step tested alone is a root preview. Its flow context survives in the
	// reserved argument even if the script belongs to a different folder.
	const flowPath = job.job_kind === 'preview' ? job.args?._FLOW_PATH : undefined
	if (job.is_flow_step || (typeof flowPath === 'string' && flowPath)) return 'Step'
	if (job.job_kind === 'flow' || isFlowPreview(job.job_kind)) return 'Flow'
}

export function jobResultLabel(job: Job, scope = jobScope(job)): string {
	if (!scope) return 'Result'
	const status =
		job.type === 'CompletedJob' && !job.success
			? job.canceled
				? 'Canceled'
				: 'Failure'
			: undefined
	return resultLabel(scope, status)
}
