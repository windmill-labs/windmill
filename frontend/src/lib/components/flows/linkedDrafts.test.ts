import { describe, expect, it, vi } from 'vitest'
import {
	DraftService,
	ResourceService,
	ScriptService,
	type FlowModule,
	type FlowValue
} from '$lib/gen'
import { UserDraft } from '$lib/userDraft.svelte'
import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
import {
	draftableScriptPath,
	linkedDraftCandidates,
	loadLinkedScriptDrafts,
	repointLinkedAgentTools,
	repointScript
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

		await loadLinkedScriptDrafts(flow, [{ path: 'u/a/agent', args: args as any }], 'ws')

		expect(calls).toEqual(['flush script u/a/tool', 'list'])
	})

	it('ties a script only an agent draft names to that agent, not one the flow names too', async () => {
		vi.spyOn(UserDraftDbSyncer, 'flush').mockResolvedValue(undefined)
		vi.spyOn(DraftService, 'listLinkedDrafts').mockResolvedValue([
			{ kind: 'script', path: 'u/a/step' },
			{ kind: 'script', path: 'u/a/tool' },
			{ kind: 'script', path: 'u/a/both' }
		] as any)
		vi.spyOn(ScriptService, 'getScriptByPath').mockImplementation((async ({ path }: any) => ({
			path,
			no_deployed: true,
			draft: { path }
		})) as any)
		const flow = {
			modules: [
				step({ type: 'script', path: 'u/a/step' }),
				step({ type: 'script', path: 'u/a/both' }),
				step({ type: 'aiagent', agent: 'u/a/agent' })
			]
		} as FlowValue
		const args = {
			tools: ['u/a/tool', 'u/a/both'].map((path) =>
				step({ tool_type: 'flowmodule', type: 'script', path })
			)
		}

		const drafts = await loadLinkedScriptDrafts(
			flow,
			[{ path: 'u/a/agent', args: args as any }],
			'ws'
		)

		expect(drafts.map((d) => [d.path, d.viaAgents])).toEqual([
			['u/a/step', []],
			['u/a/tool', ['u/a/agent']],
			['u/a/both', []]
		])
	})
})

describe('repointScript', () => {
	it('moves the steps and inline tools that run the latest version, not a pinned one or data', () => {
		const script = (extra = {}) => step({ type: 'script', path: 'u/a/old', ...extra })
		const data = { type: 'static', value: script() }
		const value = {
			modules: [
				step({ type: 'forloopflow', modules: [script()] }),
				step({ type: 'aiagent', tools: [script({ tool_type: 'flowmodule' })] }),
				script({ hash: 'h' }),
				step({ type: 'script', path: 'u/a/other', input_transforms: { x: data } })
			],
			failure_module: script(),
			preprocessor_module: script()
		} as any
		repointScript(value, 'u/a/old', 'u/a/new')
		expect(JSON.stringify(value).match(/u\/a\/\w+/g)).toEqual([
			'u/a/new',
			'u/a/new',
			'u/a/old',
			'u/a/old',
			'u/a/other',
			'u/a/new',
			'u/a/new'
		])
	})
})

describe('repointLinkedAgentTools', () => {
	it("moves the tools of an agent and of the user's draft of it, and nothing else", async () => {
		const tool = (path: string) => ({ id: 't', value: { type: 'script', path } })
		const draft = { path: 'u/a/agent', args: { model: 'mine', tools: [tool('u/a/old')] } }
		vi.spyOn(UserDraftDbSyncer, 'flush').mockResolvedValue(undefined)
		vi.spyOn(ResourceService, 'getResource').mockResolvedValue({
			value: { model: 'live', on_behalf_of: 'u/bob', tools: [tool('u/a/old'), tool('u/a/x')] },
			draft
		} as any)
		const save = vi.spyOn(UserDraft, 'save').mockReturnValue(undefined)
		const update = vi.spyOn(ResourceService, 'updateResource').mockResolvedValue('' as any)
		const flow = { modules: [step({ type: 'aiagent', agent: 'u/a/agent' })] } as any

		await repointLinkedAgentTools(flow, 'u/a/old', 'u/a/new', 'ws')

		expect(save.mock.calls[0][2]).toEqual({
			...draft,
			args: { model: 'mine', tools: [tool('u/a/new')] }
		})
		expect(update.mock.calls[0][0].requestBody).toEqual({
			value: { model: 'live', on_behalf_of: 'u/bob', tools: [tool('u/a/new'), tool('u/a/x')] },
			preserve_on_behalf_of: true
		})
	})
})
