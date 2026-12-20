import type { NodeLayout } from '../../graphBuilder.svelte'
import type { FlowRunStatus } from '../../flowRunStatus.svelte'
import { waitingRequest } from '$lib/components/agentRequest'

const NOT_RUN = '[stroke-dasharray:4_4] opacity-50'
export const RUNNING_EDGE = 'wm-running-edge'

type Point =
	| { kind: 'input' }
	| { kind: 'result' }
	| { kind: 'step' | 'join' | 'iteration'; id: string }
	| { kind: 'choice' | 'parallel'; id: string; index: number }

// Keep the diagram's synthetic nodes associated with the step whose run can prove a visit.
// Insertion indexes differ from the run's numbering, which reserves zero for Otherwise.
export function routePoint(node: NodeLayout): Point | undefined {
	switch (node.type) {
		case 'input2': return { kind: 'input' }
		case 'result': return { kind: 'result' }
		case 'module': return { kind: 'step', id: node.id }
		case 'branchOneStart': return { kind: 'choice', id: node.data.id, index: node.data.branchIndex + 1 }
		case 'branchAllStart': return { kind: 'parallel', id: node.data.id, index: node.data.branchIndex }
		case 'forLoopStart':
		case 'whileLoopStart': return { kind: 'iteration', id: node.data.id }
		case 'forLoopEnd':
		case 'whileLoopEnd':
		case 'branchAllEnd':
		case 'branchOneEnd': return { kind: 'join', id: node.data.id }
	}
}

export type EdgeRunData = {
	handler?: true
	steps?: string[]
	from?: Point
	to?: Point
	bypassed?: true | 'replaced'
}

function progress(status: FlowRunStatus, point: Point): 'visited' | 'active' | 'missed' | undefined {
	if (point.kind === 'input') return 'visited'
	if (point.kind === 'result') {
		const job = status.flowJob
		if (job?.type === 'CompletedJob' && job.success && !status.stale?.size) return 'visited'
		return
	}
	const { id } = point
	if (status.stale?.has(id) || status.keptSteps?.has(id)) return
	const state = status.getModuleState(id)
	if (!state || state.skipped || state.type === 'WaitingForPriorSteps') return
	switch (point.kind) {
		case 'choice':
			if (state.branchChosen == null) return
			return state.branchChosen === point.index ? 'visited' : 'missed'
		case 'parallel': {
			const child = state.flow_jobs?.[point.index]
			return child && !state.childRestarts?.[child]?.kept ? 'visited' : undefined
		}
		case 'iteration':
			return state.flow_jobs?.length ? 'visited' : undefined
		case 'join':
			return state.type === 'Success' ? 'visited' : undefined
		case 'step':
			if (state.type === 'InProgress' && status.flowJob?.type === 'QueuedJob' &&
				!state.approval_wait && !waitingRequest(state) && !state.flow_jobs?.length && state.branchChosen == null) {
				return 'active'
			}
			return 'visited'
	}
}

export function reachedJoin(status: FlowRunStatus | undefined, id: string): boolean {
	return !!status?.traceRun && progress(status, { kind: 'join', id }) === 'visited'
}

export function edgeRunClass(status: FlowRunStatus | undefined, data: EdgeRunData): string {
	if (!status?.showsRun || data.handler) return ''
	if (data.bypassed) return data.bypassed === 'replaced' ? 'hidden' : NOT_RUN
	if (data.steps?.some((id) => status.didNotRun(id))) return NOT_RUN
	if (!status.traceRun || !data.from || !data.to) return ''
	const from = progress(status, data.from)
	const to = progress(status, data.to)
	if (from === 'missed' || to === 'missed') return NOT_RUN
	if (!from || !to) return ''
	return to === 'active' ? RUNNING_EDGE : 'wm-run-path'
}
