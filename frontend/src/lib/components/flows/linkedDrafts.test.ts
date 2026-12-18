import { describe, expect, it } from 'vitest'
import type { FlowModule, FlowValue } from '$lib/gen'
import { draftableScriptPath, linkedDraftCandidates } from './linkedDrafts.svelte'

const step = (value: Record<string, unknown>, extra: Record<string, unknown> = {}) =>
	({ id: 'a', value: { input_transforms: {}, ...value }, ...extra }) as unknown as FlowModule

describe('draftableScriptPath', () => {
	it('matches the server swap rule', () => {
		expect(draftableScriptPath(step({ type: 'script', path: 'u/a/s' }))).toBe('u/a/s')
		expect(draftableScriptPath(step({ type: 'script', path: 'u/a/s', hash: 'h' }))).toBeUndefined()
		expect(draftableScriptPath(step({ type: 'script', path: 'hub/1/x' }))).toBeUndefined()
		expect(
			draftableScriptPath(step({ type: 'script', path: 'u/a/s', pass_flow_input_directly: true }))
		).toBeUndefined()
		expect(
			draftableScriptPath(step({ type: 'script', path: 'u/a/s' }, { apply_preprocessor: true }))
		).toBeUndefined()
	})
})

describe('linkedDraftCandidates', () => {
	const flow = (modules: FlowModule[]) => ({ modules }) as FlowValue

	it('changes when a step is pinned or relinked, not when inline code changes', () => {
		const base = linkedDraftCandidates(flow([step({ type: 'script', path: 'u/a/s' })]))
		expect(
			linkedDraftCandidates(flow([step({ type: 'script', path: 'u/a/s', hash: 'h' })]))
		).not.toBe(base)
		expect(
			linkedDraftCandidates(
				flow([step({ type: 'script', path: 'u/a/s' }), step({ type: 'rawscript', content: 'x' })])
			)
		).toBe(base)
		expect(linkedDraftCandidates(flow([step({ type: 'aiagent', agent: 'u/a/one' })]))).not.toBe(
			linkedDraftCandidates(flow([step({ type: 'aiagent', agent: 'u/a/two' })]))
		)
	})
})
