import type { FlowStatusModule } from '$lib/gen'
import type { GraphModuleState } from '../model'

export function getStraightLinePath({ sourceX, sourceY, targetY }, bendHeight = 100) {
	return `M${sourceX},${sourceY} L${sourceX},${targetY - bendHeight}`
}

export function computeBorderStatus(
	branchIndex: number,
	type: 'branchone' | 'branchall',
	graphModuleState: GraphModuleState | undefined
): FlowStatusModule['type'] | undefined {
	if (type === 'branchone') {
		const branchChosen = graphModuleState?.branchChosen

		if (branchChosen === branchIndex) {
			return graphModuleState?.type
		}
	} else {
		const child = graphModuleState?.flow_jobs?.[branchIndex]
		if (child && graphModuleState?.childRestarts?.[child]?.kept) return
		let flow_jobs_success = graphModuleState?.flow_jobs_success
		if (!flow_jobs_success) {
			// No run yet: leave the branch border neutral instead of forcing a highlight.
			return undefined
		} else {
			let status = flow_jobs_success?.[branchIndex]
			if (status == undefined) {
				return 'WaitingForExecutor'
			} else {
				return status ? 'Success' : 'Failure'
			}
		}
	}
}
