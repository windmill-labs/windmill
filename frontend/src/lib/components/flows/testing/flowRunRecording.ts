import { FlowService } from '$lib/gen'
import { buildFlowRecording } from '$lib/components/recording/runRecording'
import type { InputSchema } from '$lib/components/runs/inputFields'

export async function flowRunRecording(
	workspace: string,
	id: string,
	launch: { path: string; summary: string } | undefined,
	schema: InputSchema | undefined
) {
	const recording = await buildFlowRecording(workspace, id, launch?.path ?? '')
	const root = recording.jobs[id]
	recording.flow_path ||= root.script_path ?? ''

	// A deployed job stores its version as hex. The version endpoint returns the
	// historical schema and graph but joins them to the flow's *current* summary.
	const hash = root.job_kind === 'flow' && root.script_hash
	const version = hash && /^[a-f0-9]+$/i.test(hash) ? Number.parseInt(hash, 16) : NaN
	const deployed = Number.isSafeInteger(version)
		? await FlowService.getFlowVersion({ workspace, version }).catch(() => undefined)
		: undefined
	const value = root.raw_flow ?? deployed?.value
	if (!value) throw new Error('The flow definition for this run is unavailable.')
	recording.flow = {
		value,
		summary: launch?.summary ?? '',
		schema: schema ?? deployed?.schema
	}

	const missing = [
		!recording.flow_path && 'path',
		!launch && 'summary',
		!launch && !deployed && !schema && 'input schema'
	].filter(Boolean)
	return { recording, missing }
}
