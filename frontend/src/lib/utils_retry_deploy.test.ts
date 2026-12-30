import { describe, expect, it, vi } from 'vitest'
import { FlowService, type FlowModule } from '$lib/gen'
import { flowHasUnlockedStep, retryFlowDeploy, retryKeepsRunAs } from './utils_retry_deploy'

vi.mock('$lib/gen', () => ({
	FlowService: { getFlowByPath: vi.fn(), updateFlow: vi.fn() },
	ScriptService: {}
}))

const step = (id: string, lock?: string, language = 'bun') =>
	({ id, value: { type: 'rawscript', language, content: '', lock } }) as FlowModule
const loop = (...modules: FlowModule[]) =>
	({ id: 'l', value: { type: 'forloopflow', modules } }) as unknown as FlowModule

describe('retrying a failed deployment', () => {
	it('is of use to a flow only when a step has no lock', () => {
		expect(flowHasUnlockedStep({ value: { modules: [loop(step('a', 'x'), step('b'))] } })).toBe(
			true
		)
		expect(
			flowHasUnlockedStep({ value: { modules: [step('a', 'x')], failure_module: step('failure') } })
		).toBe(true)
		expect(flowHasUnlockedStep({ value: { modules: [step('a', ' ', 'rlang')] } })).toBe(true)
		expect(
			flowHasUnlockedStep({ value: { modules: [step('a', 'x'), step('b', '', 'bash')] } })
		).toBe(false)
	})

	it('is refused to a user who would take over the run-as identity', () => {
		const item = { on_behalf_of: 'u/service' }
		expect(retryKeepsRunAs({ username: 'writer' }, item)).toBe(false)
		expect(retryKeepsRunAs({ username: 'writer', groups: ['wm_deployers'] }, item)).toBe(true)
		expect(retryKeepsRunAs({ username: 'service' }, item)).toBe(true)
		expect(retryKeepsRunAs({ username: 'writer' }, {})).toBe(true)
	})

	it('does not deploy over a newer version of a flow', async () => {
		vi.mocked(FlowService.getFlowByPath).mockResolvedValue({ version_id: 2 } as any)
		await expect(retryFlowDeploy('w', 'f/a', 1)).rejects.toThrow('newer version')
		expect(FlowService.updateFlow).not.toHaveBeenCalled()
	})
})
