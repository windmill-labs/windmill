import { afterEach, expect, it, vi } from 'vitest'
import { ScriptService } from '$lib/gen'
import { loadStepDetails } from './stepDetails'

afterEach(() => vi.restoreAllMocks())

it('previews required inputs when present and falls back to all inputs otherwise', async () => {
	const script = { content: '', language: 'bun' }
	const properties = { channel: {}, message: {}, thread: {} }
	vi.spyOn(ScriptService, 'getHubScriptByPath')
		.mockResolvedValueOnce({ ...script, schema: { properties, required: ['message', 'removed'] } })
		.mockResolvedValueOnce({ ...script, schema: { properties } })

	const preview = () => loadStepDetails('hub', 'hub/1/slack/send_message', 'test')
	expect(await preview()).toEqual({ inputs: ['message'], required: true })
	expect(await preview()).toEqual({ inputs: ['channel', 'message', 'thread'], required: false })
})
