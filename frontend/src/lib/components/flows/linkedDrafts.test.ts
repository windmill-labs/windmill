import { describe, expect, it, vi } from 'vitest'
import { DraftService, ScriptService, type FlowModule, type FlowValue } from '$lib/gen'
import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
import {
	draftableScriptPath,
	linkedDraftCandidates,
	loadLinkedScriptDrafts
} from './linkedDrafts.svelte'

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

describe('loadLinkedScriptDrafts', () => {
	it("lands the saves of a drafted agent's tool scripts before listing the stored drafts", async () => {
		const calls: string[] = []
		vi.spyOn(UserDraftDbSyncer, 'flush').mockImplementation(async (q) => {
			calls.push(`flush ${q.itemKind} ${q.path}`)
		})
		vi.spyOn(DraftService, 'listLinkedDrafts').mockImplementation((async () => {
			calls.push('list')
			return []
		}) as any)
		const flow = { modules: [step({ type: 'aiagent', agent: 'u/a/agent' })] } as FlowValue
		const args = { tools: [step({ tool_type: 'flowmodule', type: 'script', path: 'u/a/tool' })] }

		await loadLinkedScriptDrafts(flow, [{ args: args as any }], 'ws')

		expect(calls).toEqual(['flush script u/a/tool', 'list'])
	})

	it('requires a never-deployed script the flow names, not one only an agent tool does', async () => {
		vi.spyOn(UserDraftDbSyncer, 'flush').mockResolvedValue(undefined)
		vi.spyOn(DraftService, 'listLinkedDrafts').mockResolvedValue([
			{ kind: 'script', path: 'u/a/step' },
			{ kind: 'script', path: 'u/a/tool' }
		] as any)
		vi.spyOn(ScriptService, 'getScriptByPath').mockImplementation((async ({ path }: any) => ({
			path,
			no_deployed: true,
			draft: { path }
		})) as any)
		const flow = {
			modules: [
				step({ type: 'script', path: 'u/a/step' }),
				step({ type: 'aiagent', agent: 'u/a/agent' })
			]
		} as FlowValue
		const args = { tools: [step({ tool_type: 'flowmodule', type: 'script', path: 'u/a/tool' })] }

		const drafts = await loadLinkedScriptDrafts(flow, [{ args: args as any }], 'ws')

		expect(drafts.map((d) => [d.path, d.required])).toEqual([
			['u/a/step', true],
			['u/a/tool', false]
		])
	})
})
