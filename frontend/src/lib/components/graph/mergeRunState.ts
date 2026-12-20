import type { GraphModuleState } from './model'

// A child publishes one update to all enclosing viewers. Each viewer keeps its own
// selection. Writing it into the update can carry a previous iteration into another loop.
export function mergeRunState(
	previous: GraphModuleState | undefined,
	update: GraphModuleState,
	keepType = false
): GraphModuleState {
	if (!previous) return update
	const finished = previous.type === 'Success' || previous.type === 'Failure'
	if (
		update.selectedForloop != null &&
		previous.selectedForloop != null &&
		update.selectedForloop !== previous.selectedForloop
	) {
		const next = { ...previous }
		if (update.childRestarts) next.childRestarts = update.childRestarts
		if (update.branchJobs) next.branchJobs = update.branchJobs
		if (
			update.type === 'Success' ||
			update.type === 'Failure' ||
			(update.type === 'InProgress' && !(keepType && finished))
		) {
			next.type = update.type
		}
		// A slower sibling may finish loading after the user has switched items.
		if (update.job_id === previous.selectedForloop) {
			next.args = update.args
			next.result = update.result
			next.logs = update.logs
			next.tag = update.tag
			next.memberType = update.memberType
			next.job_id = update.job_id
		}
		return next
	}

	const next = { ...update }
	if (!('selectedAttempt' in update) && previous.selectedAttempt != null) {
		next.selectedAttempt = previous.selectedAttempt
	}
	if (previous.selectedForLoopSetManually) {
		if (update.selectedForloop != null && previous.selectedForloop !== update.selectedForloop)
			return previous
		next.selectedForLoopSetManually = true
	}
	if (previous.selectedForLoopSetManually || previous.selectedForloopIndex != null) {
		next.selectedForloopIndex = previous.selectedForloopIndex
		next.selectedForloop = previous.selectedForloop
	}
	if (keepType && finished) next.type = previous.type
	return next
}
