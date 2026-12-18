import { afterEach, expect, it, vi } from 'vitest'
import { ScriptService, type OpenFlow, type Script } from '$lib/gen'
import { initHistory } from '$lib/history.svelte'
import * as infer from '$lib/infer'
import { emptySchema } from '$lib/utils'
import * as flowInfers from './flowInfers'
import { createScriptFromInlineScript, fork, insertNewFailureModule } from './flowStateUtils.svelte'

afterEach(() => vi.restoreAllMocks())

it('keeps the error handler added while a Hub handler was loading', async () => {
	vi.spyOn(flowInfers, 'loadSchemaFromModule').mockResolvedValue({
		schema: emptySchema(),
		input_transforms: {}
	})
	const flow: OpenFlow = { summary: '', value: { modules: [] } }
	const editor = {
		flowStore: { val: flow },
		flowStateStore: { val: {} },
		history: initHistory(flow)
	}
	const pending = insertNewFailureModule(editor, undefined, {
		path: 'hub/1/slack/notify',
		summary: 'Notify Slack',
		hash: undefined
	})
	await insertNewFailureModule(editor)
	expect(await pending).toBe(false)
	expect(flow.value.failure_module).toMatchObject({ id: 'failure', value: { type: 'identity' } })
})

it('forks the pinned version and keeps a configured trigger when saving it back', async () => {
	const script = {
		language: 'bun',
		content: 'export function main(channel: string) { return [channel] }',
		schema: { properties: { channel: { type: 'string' } } }
	} as Script
	const version = vi.spyOn(ScriptService, 'getScriptByHash').mockResolvedValue(script)
	vi.spyOn(infer, 'inferArgs').mockImplementation(async (_, __, schema) => {
		schema.properties.channel = { type: 'string' }
		return null
	})
	const step = { id: 'a', summary: 'Check messages', skip_if: { expr: 'flow_input.skip' } }
	const trigger = {
		is_trigger: true,
		input_transforms: { channel: { type: 'javascript', expr: 'flow_input.channel' } }
	} as const
	const linked = {
		...trigger,
		type: 'script',
		path: 'f/chat/check',
		tag_override: 'private'
	} as const
	const [inline, state] = await fork({ ...step, value: { ...linked, hash: 'pinned' } }, 'ws')
	expect(version).toHaveBeenCalledWith({ workspace: 'ws', hash: 'pinned' })
	expect(state.schema?.properties).toHaveProperty('channel')
	expect(inline).toMatchObject({
		...step,
		value: { ...trigger, type: 'rawscript', tag: 'private', content: script.content }
	})

	vi.spyOn(ScriptService, 'getScriptByPath')
		.mockRejectedValueOnce(new Error('unused path'))
		.mockResolvedValue(script)
	const create = vi.spyOn(ScriptService, 'createScript').mockResolvedValue('new')
	const [saved] = await createScriptFromInlineScript(inline, 'a', state.schema, 'f/chat/flow', 'ws')
	expect(create.mock.calls[0][0].requestBody.kind).toBe('trigger')
	expect(saved).toEqual({ ...step, value: { ...linked, path: 'f/chat/flow/check' } })
})
