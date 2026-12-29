import { beforeEach, describe, expect, it, vi } from 'vitest'
import { randomUUID } from '$lib/utils/uuid'
import type { ChatCompletionMessageParam } from 'openai/resources/chat/completions.mjs'
import {
	closeInterruptedToolBatch,
	runChatLoop,
	sendsWebSearch,
	truncateToToolPairedPrefix,
	type ChatLoopConfig
} from './chatLoop'
import type { ReasoningProviderModel } from '../reasoningRegistry'
import { OutputTokenLimitError } from './outputTokenLimit'

const mocks = vi.hoisted(() => ({
	getCompletion: vi.fn(),
	parseOpenAICompletion: vi.fn(),
	modelSupportsWebSearch: vi.fn(),
	getOpenAIResponsesCompletion: vi.fn(),
	parseOpenAIResponsesCompletion: vi.fn(),
	buildPromptCacheKey: vi.fn(),
	getAnthropicCompletion: vi.fn(),
	parseAnthropicCompletion: vi.fn(),
	resolveRequestReasoning: vi.fn(),
	resolveEffectiveReasoning: vi.fn()
}))

vi.mock('../lib', () => ({
	getCompletion: mocks.getCompletion,
	parseOpenAICompletion: mocks.parseOpenAICompletion,
	modelSupportsWebSearch: mocks.modelSupportsWebSearch
}))

vi.mock('../reasoningRegistry', async (importOriginal) => ({
	usesOpenAIResponsesApi: (await importOriginal<typeof import('../reasoningRegistry')>())
		.usesOpenAIResponsesApi,
	resolveRequestReasoning: mocks.resolveRequestReasoning,
	resolveEffectiveReasoning: mocks.resolveEffectiveReasoning
}))

vi.mock('./openai-responses', () => ({
	getOpenAIResponsesCompletion: mocks.getOpenAIResponsesCompletion,
	parseOpenAIResponsesCompletion: mocks.parseOpenAIResponsesCompletion,
	buildPromptCacheKey: mocks.buildPromptCacheKey
}))

vi.mock('./anthropic', async (importOriginal) => ({
	...(await importOriginal<typeof import('./anthropic')>()),
	getAnthropicCompletion: mocks.getAnthropicCompletion,
	parseAnthropicCompletion: mocks.parseAnthropicCompletion
}))

const tokenUsage = { prompt: 0, completion: 0, total: 0 }

function createCallbacks(): ChatLoopConfig['callbacks'] {
	return {
		onNewToken: vi.fn(),
		onMessageEnd: vi.fn(),
		setToolStatus: vi.fn(),
		removeToolStatus: vi.fn()
	}
}

function createConfig({
	workspace,
	modelProvider = { provider: 'openai', model: 'gpt-4.1' },
	callbacks = createCallbacks(),
	onWebSearchUnavailable,
	onReasoningSummaryUnavailable
}: {
	workspace: string
	modelProvider?: ReasoningProviderModel
	callbacks?: ChatLoopConfig['callbacks']
	onWebSearchUnavailable?: ChatLoopConfig['onWebSearchUnavailable']
	onReasoningSummaryUnavailable?: ChatLoopConfig['onReasoningSummaryUnavailable']
}): ChatLoopConfig {
	const messages: ChatCompletionMessageParam[] = [{ role: 'user', content: 'search this' }]

	return {
		messages,
		systemMessage: { role: 'system', content: '' },
		tools: [],
		helpers: undefined,
		abortController: new AbortController(),
		callbacks,
		modelProvider,
		clients: {
			openai: {} as ChatLoopConfig['clients']['openai'],
			anthropic: {} as ChatLoopConfig['clients']['anthropic']
		},
		workspace,
		maxIterations: 1,
		onWebSearchUnavailable,
		onReasoningSummaryUnavailable
	}
}

describe('runChatLoop web search fallback', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.modelSupportsWebSearch.mockImplementation(
			(provider, model) =>
				provider === 'openai' ||
				provider === 'anthropic' ||
				(provider === 'deepseek' && model === 'deepseek-v4-pro')
		)
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
		mocks.parseOpenAICompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
		mocks.parseAnthropicCompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
	})

	it('retries once without OpenAI web search and caches unsupported provider models', async () => {
		const callbacks = createCallbacks()
		const onWebSearchUnavailable = vi.fn()
		const workspace = `workspace-${randomUUID()}`

		mocks.getOpenAIResponsesCompletion
			.mockRejectedValueOnce(
				Object.assign(new Error("Hosted tool 'web_search' is not supported with this model"), {
					status: 400,
					error: { type: 'invalid_request_error' }
				})
			)
			.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, callbacks, onWebSearchUnavailable }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: false })
		)
		expect(onWebSearchUnavailable).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()

		await runChatLoop(createConfig({ workspace }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(3)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[2][3]).toEqual(
			expect.objectContaining({ webSearch: false })
		)
	})

	it('does not treat unrelated OpenAI tool errors as web search failures', async () => {
		const callbacks = createCallbacks()
		const workspace = `workspace-${randomUUID()}`

		mocks.getOpenAIResponsesCompletion.mockRejectedValueOnce(
			new Error('Unknown tool call: lookup_customer')
		)
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, callbacks }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(1)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
		expect(mocks.getCompletion).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()

		await runChatLoop(createConfig({ workspace }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
	})

	it('treats OpenAI hosted-tool incompatibility as web search unavailable', async () => {
		const callbacks = createCallbacks()
		const onWebSearchUnavailable = vi.fn()
		const workspace = `workspace-${randomUUID()}`

		mocks.getOpenAIResponsesCompletion
			.mockRejectedValueOnce(
				Object.assign(new Error('Hosted tools are not supported with this model'), {
					status: 400,
					error: { type: 'invalid_request_error' }
				})
			)
			.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, callbacks, onWebSearchUnavailable }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: false })
		)
		expect(onWebSearchUnavailable).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()
	})

	it('does not cache malformed web search requests as unavailable', async () => {
		const callbacks = createCallbacks()
		const workspace = `workspace-${randomUUID()}`

		mocks.getOpenAIResponsesCompletion.mockRejectedValueOnce(
			Object.assign(new Error('Invalid value for web_search.search_context_size'), {
				status: 400,
				error: { type: 'invalid_request_error' }
			})
		)
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, callbacks }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(1)
		expect(mocks.getCompletion).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()

		await runChatLoop(createConfig({ workspace }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
	})

	it('does not cache web-search rate limits as unavailable', async () => {
		const callbacks = createCallbacks()
		const workspace = `workspace-${randomUUID()}`

		mocks.getOpenAIResponsesCompletion.mockRejectedValueOnce(
			Object.assign(new Error('Rate limit exceeded for web_search'), {
				status: 429,
				error: { type: 'rate_limit_error' }
			})
		)
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, callbacks }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(1)
		expect(mocks.getCompletion).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()

		await runChatLoop(createConfig({ workspace }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
	})

	it('retries once without Anthropic web search when the model rejects it', async () => {
		const callbacks = createCallbacks()
		const onWebSearchUnavailable = vi.fn()
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = {
			provider: 'anthropic',
			model: 'claude-3-5-sonnet-latest'
		}

		mocks.getAnthropicCompletion
			.mockRejectedValueOnce(
				Object.assign(new Error('Your organization must enable web search in the Claude Console'), {
					status: 400,
					error: { type: 'invalid_request_error' }
				})
			)
			.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, callbacks, modelProvider, onWebSearchUnavailable }))

		expect(mocks.getAnthropicCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getAnthropicCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)
		expect(mocks.getAnthropicCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: false })
		)
		expect(onWebSearchUnavailable).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()
	})

	it('sends the workspace search tools on the retry once the provider refuses its own', async () => {
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = {
			provider: 'anthropic',
			model: 'claude-3-5-sonnet-latest'
		}
		const searchWeb = {
			def: { type: 'function', function: { name: 'search_web', parameters: {} } },
			fn: vi.fn()
		} as unknown as ChatLoopConfig['tools'][number]
		const config = createConfig({ workspace, modelProvider })
		Object.defineProperty(config, 'tools', {
			get: () => (sendsWebSearch(workspace, modelProvider, true) ? [] : [searchWeb])
		})

		mocks.getAnthropicCompletion
			.mockRejectedValueOnce(
				Object.assign(new Error('Your organization must enable web search in the Claude Console'), {
					status: 400,
					error: { type: 'invalid_request_error' }
				})
			)
			.mockResolvedValue({})

		await runChatLoop(config)

		const toolNames = (call: unknown[]) =>
			(call[2] as { function: { name: string } }[]).map((t) => t.function.name)
		expect(toolNames(mocks.getAnthropicCompletion.mock.calls[0])).toEqual([])
		expect(toolNames(mocks.getAnthropicCompletion.mock.calls[1])).toEqual(['search_web'])
	})

	it('sends the workspace search tools when OpenAI falls back to Completions', async () => {
		const workspace = `workspace-${randomUUID()}`
		const searchWeb = {
			def: { type: 'function', function: { name: 'search_web', parameters: {} } },
			fn: vi.fn()
		} as unknown as ChatLoopConfig['tools'][number]
		let skipResponsesApi = false
		const config = createConfig({ workspace })
		config.onSkipResponsesApi = () => {
			skipResponsesApi = true
		}
		Object.defineProperty(config, 'tools', {
			get: () => (skipResponsesApi ? [searchWeb] : [])
		})

		mocks.getOpenAIResponsesCompletion.mockRejectedValueOnce(
			new Error('Responses API is not enabled for this deployment')
		)
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(config)

		const toolNames = (call: unknown[]) =>
			(call[2] as { function: { name: string } }[]).map((t) => t.function.name)
		expect(toolNames(mocks.getOpenAIResponsesCompletion.mock.calls[0])).toEqual([])
		expect(toolNames(mocks.getCompletion.mock.calls[0])).toEqual(['search_web'])
	})

	it("sends DeepSeek's own search on its Responses API, and keeps the rest on Completions", async () => {
		const workspace = `workspace-${randomUUID()}`
		const pro = { provider: 'deepseek', model: 'deepseek-v4-pro' } as const
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, modelProvider: pro }))
		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(1)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ webSearch: true })
		)

		// A skip recorded for an OpenAI deployment does not hold for DeepSeek's endpoint.
		const afterOpenAISkip = createConfig({ workspace, modelProvider: pro })
		afterOpenAISkip.skipResponsesApi = true
		await runChatLoop(afterOpenAISkip)
		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)

		const searchOff = createConfig({ workspace, modelProvider: pro })
		searchOff.webSearch = false
		await runChatLoop(searchOff)
		await runChatLoop(
			createConfig({ workspace, modelProvider: { provider: 'deepseek', model: 'deepseek-flash' } })
		)
		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getCompletion).toHaveBeenCalledTimes(2)
	})

	it('drops DeepSeek search for an endpoint that cannot serve its Responses request', async () => {
		const workspace = `workspace-${randomUUID()}`
		const pro = { provider: 'deepseek', model: 'deepseek-v4-pro' } as const
		const searchWeb = {
			def: { type: 'function', function: { name: 'search_web', parameters: {} } },
			fn: vi.fn()
		} as unknown as ChatLoopConfig['tools'][number]
		const config = createConfig({ workspace, modelProvider: pro })
		Object.defineProperty(config, 'tools', {
			get: () => (sendsWebSearch(workspace, pro, true) ? [] : [searchWeb])
		})
		mocks.getOpenAIResponsesCompletion.mockRejectedValueOnce(
			Object.assign(new Error('404 Not Found'), { status: 404 })
		)
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(config)

		const toolNames = (call: unknown[]) =>
			(call[2] as { function: { name: string } }[]).map((t) => t.function.name)
		expect(toolNames(mocks.getCompletion.mock.calls[0])).toEqual(['search_web'])
		expect(sendsWebSearch(workspace, pro, true)).toBe(false)
	})

	const stale = () =>
		Object.assign(
			new Error(
				'400 messages.1.content.0: Invalid `signature` in `thinking` block. The block is bound to a different conversation. Remove the block.'
			),
			{ status: 400 }
		)

	it('drops the thinking Bedrock replays with tool calls when it is stale', async () => {
		const config = createConfig({
			workspace: `workspace-${randomUUID()}`,
			modelProvider: { provider: 'aws_bedrock', model: 'global.anthropic.claude-opus-5-6' }
		})
		const call = {
			id: 't1',
			type: 'function',
			function: { name: 'list', arguments: '{}' },
			extra_content: { bedrock: { signature: 's' }, google: { thought_signature: 'g' } }
		} as any
		config.messages.push(
			{ role: 'assistant', tool_calls: [call] },
			{ role: 'tool', tool_call_id: 't1', content: 'ok' }
		)

		mocks.getCompletion.mockRejectedValueOnce(stale()).mockResolvedValue({})
		mocks.parseOpenAICompletion.mockResolvedValue({ shouldContinue: false, tokenUsage })
		await runChatLoop(config)

		expect(mocks.getCompletion).toHaveBeenCalledTimes(2)
		expect(call.extra_content).toEqual({ google: { thought_signature: 'g' } })
	})

	it('drops replayed thinking for good when the API says it is stale, and retries once', async () => {
		const toolUse = { type: 'tool_use', id: 't1', name: 'list', input: {} }
		const config = createConfig({
			workspace: `workspace-${randomUUID()}`,
			modelProvider: { provider: 'anthropic', model: 'claude-opus-5-6' }
		})
		const turn = {
			role: 'assistant',
			tool_calls: [{ id: 't1', type: 'function', function: { name: 'list', arguments: '{}' } }],
			_anthropicContent: [{ type: 'thinking', thinking: 'x', signature: 's' }, toolUse]
		} as any
		config.messages.push(turn, { role: 'tool', tool_call_id: 't1', content: 'ok' })

		mocks.getAnthropicCompletion.mockRejectedValueOnce(stale()).mockResolvedValue({})
		await runChatLoop(config)

		expect(mocks.getAnthropicCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getAnthropicCompletion.mock.calls[1][0][2]._anthropicContent).toEqual([toolUse])
		// The stored message is repaired, so the next turn does not fail again.
		expect(turn._anthropicContent).toEqual([toolUse])

		// Nothing left to drop: the error surfaces instead of looping.
		const again = stale()
		mocks.getAnthropicCompletion.mockRejectedValueOnce(again)
		await expect(runChatLoop(config)).rejects.toBe(again)
	})

	it('does not retry Anthropic request errors that only mention web search input', async () => {
		const callbacks = createCallbacks()
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = {
			provider: 'anthropic',
			model: 'claude-sonnet-4-6'
		}
		const error = Object.assign(new Error('Invalid web_search query parameter'), {
			status: 400,
			error: { type: 'invalid_request_error' }
		})

		mocks.getAnthropicCompletion.mockRejectedValueOnce(error)

		await expect(runChatLoop(createConfig({ workspace, callbacks, modelProvider }))).rejects.toBe(
			error
		)

		expect(mocks.getAnthropicCompletion).toHaveBeenCalledTimes(1)
		expect(callbacks.setToolStatus).not.toHaveBeenCalled()
	})
})

describe('runChatLoop reasoning summary fallback', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.modelSupportsWebSearch.mockReturnValue(false)
		mocks.resolveRequestReasoning.mockReturnValue('high')
		mocks.resolveEffectiveReasoning.mockReturnValue('high')
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
	})

	it('retries once without the summary on the unverified-org error and caches per workspace/provider', async () => {
		const onReasoningSummaryUnavailable = vi.fn()
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = { provider: 'openai', model: 'gpt-5.1' }

		mocks.getOpenAIResponsesCompletion
			.mockRejectedValueOnce(
				Object.assign(
					new Error('Your organization must be verified to generate reasoning summaries.'),
					{
						status: 400,
						param: 'reasoning.summary',
						code: 'unsupported_value',
						error: { type: 'invalid_request_error' }
					}
				)
			)
			.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, modelProvider, onReasoningSummaryUnavailable }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ reasoningSummary: true })
		)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ reasoningSummary: false })
		)
		expect(onReasoningSummaryUnavailable).toHaveBeenCalledTimes(1)
		expect(mocks.getCompletion).not.toHaveBeenCalled()

		// Cached: a later run in the same workspace skips the summary outright,
		// but a different model on the same provider shares the cache entry.
		await runChatLoop(
			createConfig({
				workspace,
				modelProvider: { provider: 'openai', model: 'o3' }
			})
		)

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(3)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[2][3]).toEqual(
			expect.objectContaining({ reasoningSummary: false })
		)
	})

	it('composes with the web-search fallback when the errors arrive web-search first', async () => {
		mocks.modelSupportsWebSearch.mockReturnValue(true)
		const onReasoningSummaryUnavailable = vi.fn()
		const onWebSearchUnavailable = vi.fn()
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = { provider: 'openai', model: 'gpt-5.1' }

		mocks.getOpenAIResponsesCompletion
			.mockRejectedValueOnce(
				Object.assign(new Error("Hosted tool 'web_search' is not supported with this model"), {
					status: 400,
					error: { type: 'invalid_request_error' }
				})
			)
			.mockRejectedValueOnce(
				Object.assign(
					new Error('Your organization must be verified to generate reasoning summaries.'),
					{
						status: 400,
						param: 'reasoning.summary',
						code: 'unsupported_value',
						error: { type: 'invalid_request_error' }
					}
				)
			)
			.mockResolvedValue({})

		await runChatLoop(
			createConfig({
				workspace,
				modelProvider,
				onReasoningSummaryUnavailable,
				onWebSearchUnavailable
			})
		)

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(3)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ webSearch: true, reasoningSummary: true })
		)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ webSearch: false, reasoningSummary: true })
		)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[2][3]).toEqual(
			expect.objectContaining({ webSearch: false, reasoningSummary: false })
		)
		expect(onWebSearchUnavailable).toHaveBeenCalledTimes(1)
		expect(onReasoningSummaryUnavailable).toHaveBeenCalledTimes(1)
		expect(mocks.getCompletion).not.toHaveBeenCalled()
	})

	it('does not request a summary when reasoning is explicitly off via a disable token', async () => {
		// gpt-5.1+ reasoning is turned off with the explicit 'none' effort on the
		// wire, while the effective reasoning resolves to undefined.
		mocks.resolveRequestReasoning.mockReturnValue('none')
		mocks.resolveEffectiveReasoning.mockReturnValue(undefined)
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		const workspace = `workspace-${randomUUID()}`

		await runChatLoop(
			createConfig({ workspace, modelProvider: { provider: 'openai', model: 'gpt-5.1' } })
		)

		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ reasoningEffort: 'none', reasoningSummary: false })
		)
	})
})

describe('runChatLoop prompt cache key fallback', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.modelSupportsWebSearch.mockReturnValue(false)
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
		mocks.resolveEffectiveReasoning.mockReturnValue(undefined)
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
		mocks.parseOpenAICompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
	})

	it('retries once without the key when the endpoint rejects it, and caches that', async () => {
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = { provider: 'openai', model: 'gpt-5.6' }
		const promptCacheKey = `${workspace}:openai:gpt-5.6:chat`
		mocks.buildPromptCacheKey.mockReturnValue(promptCacheKey)

		mocks.getOpenAIResponsesCompletion
			.mockRejectedValueOnce(
				Object.assign(new Error('Unrecognized request argument supplied: prompt_cache_key'), {
					status: 400,
					param: 'prompt_cache_key'
				})
			)
			.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, modelProvider }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(2)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][3]).toEqual(
			expect.objectContaining({ promptCacheKey })
		)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[1][3]).toEqual(
			expect.objectContaining({ promptCacheKey: undefined })
		)
		// The rejection belongs to the endpoint, so a later run skips the key outright
		// rather than paying the failed round-trip again.
		expect(mocks.getCompletion).not.toHaveBeenCalled()

		await runChatLoop(createConfig({ workspace, modelProvider }))

		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(3)
		expect(mocks.getOpenAIResponsesCompletion.mock.calls[2][3]).toEqual(
			expect.objectContaining({ promptCacheKey: undefined })
		)
	})

	it('does not treat an unrelated 400 as a prompt cache key rejection', async () => {
		const workspace = `workspace-${randomUUID()}`
		const modelProvider: ReasoningProviderModel = { provider: 'openai', model: 'gpt-5.6' }
		mocks.buildPromptCacheKey.mockReturnValue(`${workspace}:openai:gpt-5.6:chat`)

		mocks.getOpenAIResponsesCompletion.mockRejectedValue(
			Object.assign(new Error('context_length_exceeded'), { status: 400 })
		)
		mocks.getCompletion.mockResolvedValue({})

		await runChatLoop(createConfig({ workspace, modelProvider }))

		// Falls through to the Completions API instead of burning a retry on the key.
		expect(mocks.getOpenAIResponsesCompletion).toHaveBeenCalledTimes(1)
		expect(mocks.getCompletion).toHaveBeenCalledTimes(1)
	})
})

describe('runChatLoop lastIterationUsage', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
	})

	it('keeps the usage of the last completion that reported it', async () => {
		const workspace = `workspace-${randomUUID()}`
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion
			.mockResolvedValueOnce({
				shouldContinue: true,
				tokenUsage: { prompt: 1000, completion: 50, total: 1050 }
			})
			.mockResolvedValueOnce({
				shouldContinue: false,
				tokenUsage: { prompt: 1200, completion: 80, total: 1280 }
			})

		const result = await runChatLoop({ ...createConfig({ workspace }), maxIterations: 2 })

		expect(result.lastIterationUsage).toEqual({ prompt: 1200, completion: 80, total: 1280 })
		// the aggregate keeps summing across iterations
		expect(result.tokenUsage).toMatchObject({ prompt: 2200, completion: 130, total: 2330 })
	})

	it('ignores empty usage reports and returns null when none are real', async () => {
		const workspace = `workspace-${randomUUID()}`
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage: { prompt: 0, completion: 0, total: 0 }
		})

		const result = await runChatLoop(createConfig({ workspace }))

		expect(result.lastIterationUsage).toBeNull()
	})
})

describe('runChatLoop output token limit', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
	})

	it('fails a truncated Responses iteration instead of replaying it on the Completions API', async () => {
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion.mockRejectedValue(new OutputTokenLimitError())

		await expect(
			runChatLoop(createConfig({ workspace: `workspace-${randomUUID()}` }))
		).rejects.toBeInstanceOf(OutputTokenLimitError)
		expect(mocks.getCompletion).not.toHaveBeenCalled()
	})
})

// Builders for the message shapes the chat loop accumulates.
const assistant = (content: string): ChatCompletionMessageParam => ({ role: 'assistant', content })
const assistantTools = (...ids: string[]): ChatCompletionMessageParam => ({
	role: 'assistant',
	content: '',
	tool_calls: ids.map((id) => ({
		id,
		type: 'function',
		function: { name: 'do_thing', arguments: '{}' }
	}))
})
describe('runChatLoop per-chat tool schemas', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({ shouldContinue: false, tokenUsage })
	})

	// The def `schemaFor` returns is the chat's own: it must be what the provider is sent and
	// what the tool is dispatched with, while the shared tool object keeps its own.
	it('sends and dispatches the def schemaFor returns, leaving the shared tool alone', async () => {
		const base = { type: 'function', function: { name: 'dyn', parameters: {} } } as any
		const perChat = {
			type: 'function',
			function: { name: 'dyn', parameters: { marked: 1 } }
		} as any
		const shared = { def: base, fn: async () => '', schemaFor: async () => perChat }

		await runChatLoop({ ...createConfig({ workspace: `ws-${randomUUID()}` }), tools: [shared] })

		expect(mocks.getOpenAIResponsesCompletion.mock.calls[0][2]).toEqual([perChat])
		expect(mocks.parseOpenAIResponsesCompletion.mock.calls[0][4][0].def).toBe(perChat)
		expect(shared.def).toBe(base)
	})
})

const tool = (id: string): ChatCompletionMessageParam => ({
	role: 'tool',
	tool_call_id: id,
	content: 'result'
})
const user = (content: string): ChatCompletionMessageParam => ({ role: 'user', content })

describe('closeInterruptedToolBatch', () => {
	it('keeps the answered half of a batch still executing, pairing the rest', () => {
		// The model asked for two tools in one message; the first wrote a script
		// (a real side effect) and the second is still going. Truncating would drop
		// both, so the restored chat would not know the script exists.
		const msgs = [assistantTools('a', 'b'), tool('a')]
		expect(closeInterruptedToolBatch(msgs, 'stopped')).toEqual([
			assistantTools('a', 'b'),
			tool('a'),
			{ role: 'tool', tool_call_id: 'b', content: 'stopped' }
		])
	})

	it('leaves an already-paired transcript alone', () => {
		const msgs = [assistantTools('a'), tool('a'), assistant('done')]
		expect(closeInterruptedToolBatch(msgs, 'stopped')).toEqual(msgs)
	})
})

describe('truncateToToolPairedPrefix', () => {
	it('returns an empty array unchanged', () => {
		expect(truncateToToolPairedPrefix([])).toEqual([])
	})

	it('drops a trailing dangling tool_call (aborted before the result)', () => {
		const msgs = [assistantTools('a')]
		expect(truncateToToolPairedPrefix(msgs)).toEqual([])
	})

	it('drops a partially-answered batch entirely (A answered, B missing)', () => {
		const msgs = [assistantTools('a', 'b'), tool('a')]
		expect(truncateToToolPairedPrefix(msgs)).toEqual([])
	})

	it('keeps text + a completed round-trip, then drops the dangling tail', () => {
		const msgs = [
			assistant('let me check'),
			assistantTools('a'),
			tool('a'),
			assistant('more'),
			assistantTools('b') // dangling
		]
		expect(truncateToToolPairedPrefix(msgs)).toEqual([
			assistant('let me check'),
			assistantTools('a'),
			tool('a'),
			assistant('more')
		])
	})

	it('treats a user message as a valid boundary only when no tool calls are pending', () => {
		const ok = [assistantTools('a'), tool('a'), user('next')]
		expect(truncateToToolPairedPrefix(ok)).toEqual(ok)

		const dangling = [assistantTools('a'), user('next')]
		expect(truncateToToolPairedPrefix(dangling)).toEqual([])
	})

	it('leaves a valid full conversation unchanged (no loss on the normal path)', () => {
		const msgs = [
			assistant('thinking'),
			assistantTools('a', 'b'),
			tool('a'),
			tool('b'),
			assistant('done')
		]
		expect(truncateToToolPairedPrefix(msgs)).toEqual(msgs)
	})
})

describe('runChatLoop history sanitization', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.modelSupportsWebSearch.mockReturnValue(false)
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({
			shouldContinue: false,
			tokenUsage
		})
	})

	it('replaces unparseable historical tool_call arguments before sending, without mutating the stored history', async () => {
		const config = createConfig({ workspace: `workspace-${randomUUID()}` })
		const poisoned: ChatCompletionMessageParam = {
			role: 'assistant',
			tool_calls: [
				{
					id: 'call_1',
					type: 'function',
					function: { name: 'patch_app_file', arguments: '{"path": "u/x", "old_string": "trunc' }
				}
			]
		}
		config.messages.push(poisoned, {
			role: 'tool',
			tool_call_id: 'call_1',
			content: 'Error while calling tool'
		})

		await runChatLoop(config)

		const sent = mocks.getOpenAIResponsesCompletion.mock.calls[0][0] as any[]
		const sentAssistant = sent.find((m) => m.role === 'assistant' && m.tool_calls)
		expect(sentAssistant.tool_calls[0].function.arguments).toBe('{}')
		expect((poisoned as any).tool_calls[0].function.arguments).toContain('trunc')
	})
})

describe('runChatLoop mid-turn messages', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.modelSupportsWebSearch.mockReturnValue(false)
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
	})

	// Ahead of a batch's tool results, the providers reject the request for an unanswered
	// tool call; kept out of the history, the next request would no longer show it.
	it('adds the message after the tool results, for the next request and the history', async () => {
		const config = createConfig({
			workspace: `workspace-${randomUUID()}`,
			modelProvider: { provider: 'groq', model: 'llama-3.3-70b-versatile' }
		})
		config.maxIterations = 2
		const midTurn = user('use Postgres instead')
		config.takeMidTurnMessage = vi.fn().mockReturnValueOnce(midTurn)
		mocks.getCompletion.mockResolvedValue({})
		mocks.parseOpenAICompletion
			.mockImplementationOnce(async (_completion, _callbacks, messages, addedMessages) => {
				messages.push(assistantTools('call_1'), tool('call_1'))
				addedMessages.push(assistantTools('call_1'), tool('call_1'))
				return { shouldContinue: true, tokenUsage }
			})
			.mockResolvedValueOnce({ shouldContinue: false, tokenUsage })

		const result = await runChatLoop(config)

		expect(config.takeMidTurnMessage).toHaveBeenCalledTimes(1)
		expect(mocks.getCompletion.mock.calls[1][0].slice(-3)).toEqual([
			assistantTools('call_1'),
			tool('call_1'),
			midTurn
		])
		expect(result.addedMessages).toEqual([assistantTools('call_1'), tool('call_1'), midTurn])
	})
})

describe('runChatLoop per-iteration vision gating', () => {
	beforeEach(() => {
		vi.resetAllMocks()
		mocks.modelSupportsWebSearch.mockReturnValue(false)
		mocks.resolveRequestReasoning.mockReturnValue(undefined)
	})

	// The loop owns the vision strip entirely — the caller passes the full
	// history even for a known text-only model (see AIChatManager.chatRequest).
	it('strips image parts from the first iteration on a known text-only model', async () => {
		const config = createConfig({
			workspace: `workspace-${randomUUID()}`,
			modelProvider: { provider: 'groq', model: 'llama-3.3-70b-versatile' }
		})
		config.messages.splice(0, config.messages.length, {
			role: 'user',
			content: [
				{ type: 'text', text: 'earlier turn' },
				{ type: 'image_url', image_url: { url: 'data:image/png;base64,IMG' } }
			]
		} as any)
		mocks.getCompletion.mockResolvedValue({})
		mocks.parseOpenAICompletion.mockResolvedValue({ shouldContinue: false, tokenUsage })

		await runChatLoop(config)

		expect(mocks.getCompletion).toHaveBeenCalled()
		expect(JSON.stringify(mocks.getCompletion.mock.calls[0][0])).not.toContain('image_url')
	})

	// The model selector stays enabled while the loop runs, and the loop re-reads
	// the model each iteration. The vision gate has to be re-applied at the same
	// cadence: filtering once at send start would ship the history's image parts
	// to a text-only model the user switched to mid-turn.
	it('strips image parts when the model switches to a text-only one mid-loop', async () => {
		const config = createConfig({ workspace: `workspace-${randomUUID()}` })
		config.maxIterations = 2
		config.messages.splice(0, config.messages.length, {
			role: 'user',
			content: [
				{ type: 'text', text: 'look at this' },
				{ type: 'image_url', image_url: { url: 'data:image/png;base64,IMG' } }
			]
		} as any)
		// vision model on the first iteration, known text-only on the second
		let iteration = 0
		Object.defineProperty(config, 'modelProvider', {
			get: () =>
				iteration === 0
					? { provider: 'openai', model: 'gpt-4.1' }
					: { provider: 'groq', model: 'llama-3.3-70b-versatile' }
		})
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion.mockImplementation(async () => {
			iteration++
			return { shouldContinue: true, tokenUsage }
		})
		mocks.getCompletion.mockResolvedValue({})
		mocks.parseOpenAICompletion.mockResolvedValue({ shouldContinue: false, tokenUsage })

		await runChatLoop(config)

		// the vision iteration carries the image...
		const first = mocks.getOpenAIResponsesCompletion.mock.calls[0][0]
		expect(JSON.stringify(first)).toContain('image_url')
		// ...the text-only iteration must not
		expect(mocks.getCompletion).toHaveBeenCalled()
		const second = mocks.getCompletion.mock.calls[0][0]
		expect(JSON.stringify(second)).not.toContain('image_url')
	})

	// A history whose images together exceed the provider request-size limit gets
	// the whole request rejected with a 413 the vision-rejection fallback cannot
	// classify — the loop must keep the outbound copy under the byte cap.
	it('drops the oldest images when the history exceeds the total byte cap', async () => {
		const config = createConfig({ workspace: `workspace-${randomUUID()}` })
		const bigImage = () => ({
			type: 'image_url',
			// two of these exceed MAX_TOTAL_IMAGE_BYTES (12MB decoded)
			image_url: { url: 'data:image/png;base64,' + 'A'.repeat(9_000_000) }
		})
		config.messages.splice(
			0,
			config.messages.length,
			{ role: 'user', content: [{ type: 'text', text: 'old' }, bigImage()] } as any,
			{ role: 'assistant', content: 'ok' },
			{ role: 'user', content: [{ type: 'text', text: 'new' }, bigImage()] } as any
		)
		mocks.getOpenAIResponsesCompletion.mockResolvedValue({})
		mocks.parseOpenAIResponsesCompletion.mockResolvedValue({ shouldContinue: false, tokenUsage })

		await runChatLoop(config)

		const sent = mocks.getOpenAIResponsesCompletion.mock.calls[0][0] as any[]
		const users = sent.filter((m) => m.role === 'user')
		// the oldest message's image is stripped to a placeholder...
		expect(users[0].content.some((p: any) => p.type === 'image_url')).toBe(false)
		expect(JSON.stringify(users[0].content)).toContain('[image omitted]')
		// ...the newest keeps its image part
		expect(users[1].content.some((p: any) => p.type === 'image_url')).toBe(true)
		// the stored history is untouched
		expect((config.messages[0] as any).content.some((p: any) => p.type === 'image_url')).toBe(true)
	})
})
