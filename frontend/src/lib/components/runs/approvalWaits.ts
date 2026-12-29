import type { FlowModule, Job } from '$lib/gen'

export type ApprovalWait = {
	/** The run the step belongs to: the root run, or a subflow, branch or loop run under it. */
	job: Job
	module: FlowModule
	/** The step's id, chained after the subflow steps leading to it (`outer:r:s`). */
	chainedId: string
	/** First id of the chain. Step ids are unique across a flow, loop and branch steps included,
	 * so that one is a node of the root run's graph. */
	graphStep: string
}

/** Every approval `job` waits on: its own step, or one in a run nested under it (a subflow,
 * branch or loop run), which the graph shows inside the step holding it. */
export function approvalWaits(
	job: Job,
	suspendStatus: Record<string, { job: Job; prefix?: string }> | undefined
): ApprovalWait[] {
	const step = job.flow_status?.step ?? 0
	const own =
		job.flow_status?.modules?.[step]?.type === 'WaitingForEvents'
			? job.raw_flow?.modules?.[step - 1]
			: undefined
	if (own?.suspend) return [{ job, module: own, chainedId: own.id, graphStep: own.id }]
	return Object.values(suspendStatus ?? {}).flatMap(({ job: waiting, prefix }): ApprovalWait[] => {
		const module = waiting.raw_flow?.modules?.[(waiting.flow_status?.step ?? 0) - 1]
		if (waiting.id === job.id || !module?.suspend) return []
		// The prefix chains the subflow steps leading to the run, not loops or branches.
		const chain = [...(prefix?.split(':').filter(Boolean) ?? []), module.id]
		return [{ job: waiting, module, chainedId: chain.join(':'), graphStep: chain[0] }]
	})
}
