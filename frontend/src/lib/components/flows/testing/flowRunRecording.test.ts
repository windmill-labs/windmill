import { expect, it, vi } from 'vitest'
import { flowRunRecording } from './flowRunRecording'

const { getJob, getFlowVersion } = vi.hoisted(() => ({ getJob: vi.fn(), getFlowVersion: vi.fn() }))
vi.mock('$lib/gen', () => ({
	JobService: { getJob, getJobLogs: async () => '' },
	FlowService: { getFlowVersion }
}))

const root = { id: 'run', script_path: 'f/ops/orders', raw_flow: { modules: [] } }

it('exports a preview with its launch metadata and the graph the job actually ran', async () => {
	getJob.mockResolvedValueOnce({ ...root, job_kind: 'flowpreview' })
	const schema = { order: ['order_id'] }
	const launch = { path: root.script_path, summary: 'Order check' }
	const { recording, missing } = await flowRunRecording('ws', root.id, launch, schema)
	expect(recording.flow).toEqual({ value: root.raw_flow, summary: launch.summary, schema })
	expect(missing).toEqual([])
})

it('uses the deployed version’s schema but ignores its current path and summary', async () => {
	getJob.mockResolvedValueOnce({ ...root, job_kind: 'flow', script_hash: '0000000000000b8f' })
	const schema = { order: ['amount'] }
	getFlowVersion.mockResolvedValueOnce({ path: 'f/ops/renamed', summary: 'Later', schema })
	const { recording, missing } = await flowRunRecording('ws', root.id, undefined, undefined)
	expect(getFlowVersion).toHaveBeenCalledWith({ workspace: 'ws', version: 2959 })
	expect(recording.flow_path).toBe(root.script_path)
	expect(recording.flow).toEqual({ value: root.raw_flow, summary: '', schema })
	expect(missing).toEqual(['summary'])
})
