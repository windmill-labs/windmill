import { describe, expect, it, vi } from 'vitest'
import {
	AppService,
	DraftService,
	FlowService,
	ResourceService,
	ScriptService,
	type FlowModule,
	type FlowValue
} from '$lib/gen'
import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
import {
	draftableScriptPath,
	linkedDraftCandidates,
	loadLinkedScriptDrafts,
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

describe('a renamed script that a drafted agent has as a tool', () => {
	const load = async (noDeployed: boolean) => {
		vi.spyOn(UserDraftDbSyncer, 'flush').mockResolvedValue(undefined)
		vi.spyOn(DraftService, 'listLinkedDrafts').mockResolvedValue([
			{ kind: 'script', path: 'u/a/old' }
		] as any)
		vi.spyOn(ScriptService, 'getScriptByPath').mockResolvedValue({
			no_deployed: noDeployed,
			draft: { path: 'u/a/new' }
		} as any)
		vi.spyOn(FlowService, 'listFlowPathsFromWorkspaceRunnable').mockResolvedValue(['u/a/f'])
		vi.spyOn(AppService, 'listAppPathsFromWorkspaceRunnable').mockResolvedValue([])
		vi.spyOn(ScriptService, 'listScriptPathsFromWorkspaceRunnable').mockResolvedValue([])
		vi.spyOn(ResourceService, 'listResource').mockResolvedValue([])
		const script = step({ type: 'script', path: 'u/a/old' })
		const args = { tools: [script] } as any
		const flow = { modules: [script] } as any
		return (await loadLinkedScriptDrafts(flow, [{ path: 'u/a/agent', args }], 'ws', 'u/a/f'))[0]
	}

	it('leaves the agent on the version deployed at the old path, and refuses when there is none', async () => {
		expect(await load(false)).toMatchObject({ usedElsewhere: ['u/a/agent'], refusal: undefined })
		expect((await load(true)).refusal).toContain('u/a/agent')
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
