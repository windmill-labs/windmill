import { describe, it, expect } from 'vitest'
import { edgeRunClass, RUNNING_EDGE } from './edgeRunClass'
import type { FlowRunStatus } from '../../flowRunStatus.svelte'

const status = (notRun: string[] = []) =>
	({
		showsRun: true,
		didNotRun: (id: string) => notRun.includes(id)
	}) as unknown as FlowRunStatus

describe('edgeRunClass', () => {
	it("draws a handler's edge plain, even next to a step that did not run", () => {
		expect(edgeRunClass(status(['a']), { handler: true, steps: ['a'] })).toBe('')
	})

	it('hides a replaced exit and fades a bypassed one or one through a step that did not run', () => {
		expect(edgeRunClass(status(), { bypassed: 'replaced' })).toBe('hidden')
		expect(edgeRunClass(status(), { bypassed: true })).toContain('dasharray')
		expect(edgeRunClass(status(['b']), { steps: ['a', 'b'] })).toContain('dasharray')
		expect(edgeRunClass(status(), { steps: ['a', 'b'] })).toBe('')
	})

	it('follows the actual decision, including Otherwise, and drops the path after an edit', () => {
		const run = {
			...status(), traceRun: true,
			getModuleState: () => ({ type: 'Success', branchChosen: 0 })
		} as unknown as FlowRunStatus
		const exit = (index: number) => edgeRunClass(run, {
			from: { kind: 'step', id: 'check' },
			to: { kind: 'choice', id: 'check', index }
		})
		expect(exit(0)).toBe('wm-run-path')
		expect(exit(1)).toContain('dasharray')
		run.stale = new Set(['check'])
		expect(exit(0)).toBe('')
		expect(exit(1)).toBe('')
	})

	it('marks just the running work, never a wait, a reused step or a completed run', () => {
		const edgeTo = (state: object, done = false, kept = false) => edgeRunClass({
			...status(), traceRun: true,
			flowJob: { type: done ? 'CompletedJob' : 'QueuedJob' },
			keptSteps: kept ? new Set(['a']) : undefined,
			getModuleState: () => state
		} as unknown as FlowRunStatus, { from: { kind: 'input' }, to: { kind: 'step', id: 'a' } })
		const working = { type: 'InProgress' }
		expect(edgeTo(working)).toBe(RUNNING_EDGE)
		expect(edgeTo({ ...working, agent_actions: [{type: 'approval'}] })).not.toBe(RUNNING_EDGE)
		expect(edgeTo({ type: 'WaitingForEvents' })).not.toBe(RUNNING_EDGE)
		expect(edgeTo({ ...working, flow_jobs: ['child'] })).not.toBe(RUNNING_EDGE)
		expect(edgeTo(working, true)).not.toBe(RUNNING_EDGE)
		expect(edgeTo(working, false, true)).toBe('')
	})
})
