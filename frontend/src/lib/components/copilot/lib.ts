import type { AIProvider, AIProviderModel } from '$lib/gen'
import { workspaceStore, type DBSchema, type SQLSchema } from '$lib/stores'
import type { IntrospectionQuery } from 'graphql'
import OpenAI from 'openai'
import type {
	ChatCompletionChunk,
	ChatCompletionCreateParams,
	ChatCompletionCreateParamsNonStreaming,
	ChatCompletionCreateParamsStreaming,
	ChatCompletionMessageFunctionToolCall,
	ChatCompletionMessageParam
} from 'openai/resources/index.mjs'
import Anthropic from '@anthropic-ai/sdk'
import { get, type Writable } from 'svelte/store'
import { OpenAPI, ResourceService, type Script } from '../../gen'
import { apiPath } from '$lib/apiPathParams'
import { EDIT_CONFIG, FIX_CONFIG, GEN_CONFIG } from './prompts'
import {
	getKnownModelMaxOutputTokens,
	requiresMaxCompletionTokens,
	usesAnthropicMessagesApi,
	usesOpenRouterPromptCaching
} from './modelConfig'
import {
	applyReasoningToConfig,
	completionsRejectsToolsWithReasoning,
	explicitOffToken,
	requestsReasoning,
	resolveRequestReasoning,
	stripLegacyThinkingSuffix,
	usesOpenAIResponsesApi,
	type ReasoningEffort,
	type ReasoningProviderModel
} from './reasoningRegistry'
import { formatResourceTypes } from './utils'
import {
	appendPendingToolImages,
	processToolCall,
	type LiveToolSet,
	queuedToolStatus,
	type Tool,
	type ToolCallbacks
} from './chat/shared'
import { OutputTokenLimitError } from './chat/outputTokenLimit'
import { hasValidToolCallArguments } from './chat/toolCallArguments'
import {
	getNonStreamingOpenAIResponsesCompletion,
	getOpenAIResponsesCompletionStream
} from './chat/openai-responses'
import { convertOpenAIToAnthropicMessages } from './chat/anthropic'
import type { Stream } from 'openai/core/streaming.mjs'
import { generateRandomString } from '$lib/utils'
import {
	copilotInfo,
	getCurrentModel,
	getMetadataModel,
	resolveMetadataModelFor,
	resolveModelFor,
	type AiTarget,
	type CopilotInfo
} from '$lib/aiStore'
import {
	emptyChatTokenUsage,
	openAICompletionsUsageToChatTokenUsage,
	type ChatTokenUsage
} from './chat/tokenUsage'
import {
	buildAssistantTextMessage,
	buildAssistantToolCallMessage,
	splitContentDelta,
	getReasoningContentDelta
} from './chat/openaiReasoning'
import { parseFimCompletionChoice } from './fim'
import { aiClientWorkspace, setAiClientWorkspace } from './aiClientWorkspace'
import { AI_PROVIDERS, DECISION_AI_PROVIDERS, type ChatAIProvider } from './aiProviders'

export const SUPPORTED_LANGUAGES = new Set(Object.keys(GEN_CONFIG.prompts))

export {
	AI_PROVIDERS,
	DECISION_AI_PROVIDERS,
	aiProviderDetails,
	type AIProviderDetails,
	type ChatAIProvider
} from './aiProviders'

export interface ModelResponse {
	id: string
	object: string
	created: number
	owned_by: string
	lifecycle_status: string
	capabilities: {
		completion: boolean
		chat_completion: boolean
	}
}

/** `boundedJson` is imported only when a caller asks for a cap: this module is already slow to
 * load, and a static edge is paid by every importer. */
async function readListing(response: Response, maxBytes: number | undefined): Promise<unknown> {
	if (maxBytes === undefined) {
		return response.json()
	}
	const { readJsonWithLimit } = await import('./boundedJson')
	return readJsonWithLimit(response, maxBytes)
}

export async function fetchAvailableModels(
	resourcePath: string,
	workspace: string,
	provider: AIProvider,
	signal?: AbortSignal,
	/** Cap on the listing response, for callers that fetch without a user asking. */
	maxBytes?: number
): Promise<string[]> {
	// Neither decision provider has an OpenAI-shaped listing: TypeSafe's names models with `name`
	// and serves one under aliases, and Workers AI's catalog spans every model it hosts.
	if (provider === 'typesafe' || provider === 'cloudflare') {
		return DECISION_AI_PROVIDERS[provider].defaultModels
	}

	// Handle AWS Bedrock separately (needs both foundation-models and inference-profiles)
	if (provider === 'aws_bedrock') {
		const headers = {
			'X-Resource-Path': resourcePath,
			'X-Provider': provider
		}

		// Fetch both foundation models and inference profiles
		const [foundationModelsResp, inferenceProfilesResp] = await Promise.all([
			fetch(location.origin + OpenAPI.BASE + apiPath`/w/${workspace}/ai/proxy/foundation-models`, {
				signal,
				headers
			}),
			fetch(location.origin + OpenAPI.BASE + apiPath`/w/${workspace}/ai/proxy/inference-profiles`, {
				signal,
				headers
			})
		])

		if (!foundationModelsResp.ok) {
			console.error('Failed to fetch foundation models', foundationModelsResp)
			throw new Error('Failed to fetch foundation models for AWS Bedrock')
		}

		const foundationModelsData = (await readListing(foundationModelsResp, maxBytes)) as {
			modelSummaries: Array<{
				modelId: string
				modelArn: string
				inputModalities: string[]
				outputModalities: string[]
				inferenceTypesSupported: string[]
			}>
		}

		// Inference profiles fetch might fail in some regions/accounts
		let inferenceProfiles: Array<{
			inferenceProfileId: string
			models: Array<{ modelArn: string }>
		}> = []

		if (inferenceProfilesResp.ok) {
			const inferenceProfilesData = (await readListing(inferenceProfilesResp, maxBytes)) as {
				inferenceProfileSummaries: Array<{
					inferenceProfileId: string
					models: Array<{ modelArn: string }>
				}>
			}
			inferenceProfiles = inferenceProfilesData.inferenceProfileSummaries || []
		} else {
			console.warn('Failed to fetch inference profiles, will use direct model IDs only')
		}

		// Filter to TEXT-capable models
		const textModels = foundationModelsData.modelSummaries.filter(
			(m) => m.inputModalities?.includes('TEXT') && m.outputModalities?.includes('TEXT')
		)

		const onDemandModels = textModels
			.filter(
				(model) =>
					model.inferenceTypesSupported?.includes('ON_DEMAND') &&
					!model.inferenceTypesSupported?.includes('INFERENCE_PROFILE')
			)
			.map((model) => model.modelId)
		const inferenceModels = inferenceProfiles.map((profile) => profile.inferenceProfileId)
		const modelIds = [...onDemandModels, ...inferenceModels]

		// Sort by default models
		const defaultModels = AI_PROVIDERS[provider]?.defaultModels || []
		return modelIds.sort((a, b) => {
			const aInDefault = defaultModels.includes(a)
			const bInDefault = defaultModels.includes(b)
			if (aInDefault && !bInDefault) return -1
			if (!aInDefault && bInDefault) return 1
			return 0
		})
	}

	// Standard provider handling
	const endpoint = 'models'
	const models = await fetch(
		location.origin + OpenAPI.BASE + apiPath`/w/${workspace}/ai/proxy/${endpoint}`,
		{
			signal,
			headers: {
				'X-Resource-Path': resourcePath,
				'X-Provider': provider,
				...(provider === 'anthropic' ? { 'anthropic-version': '2023-06-01' } : {})
			}
		}
	)
	if (!models.ok) {
		console.error('Failed to fetch models for provider', provider, models)
		throw new Error(`Failed to fetch models for provider ${provider}`)
	}

	const data = (await readListing(models, maxBytes)) as { data: ModelResponse[] }
	if (data.data.length > 0) {
		const sortFunc = (provider: AIProvider) => (a: string, b: string) => {
			// First prioritize models in defaultModels array
			const defaultModels = AI_PROVIDERS[provider]?.defaultModels || []
			const aInDefault = defaultModels.includes(a)
			const bInDefault = defaultModels.includes(b)

			if (aInDefault && !bInDefault) return -1
			if (!aInDefault && bInDefault) return 1
			return 0
		}
		switch (provider) {
			case 'openai':
				return data.data
					.filter(
						(m) => m.id.startsWith('gpt-') || m.id.startsWith('o') || m.id.startsWith('codex')
					)
					.map((m) => m.id)
					.sort(sortFunc(provider))
			case 'azure_openai':
				return data.data
					.filter(
						(m) =>
							(m.id.startsWith('gpt-') || m.id.startsWith('o') || m.id.startsWith('codex')) &&
							m.lifecycle_status !== 'deprecated'
					)
					.map((m) => m.id)
					.sort(sortFunc(provider))
			case 'googleai':
				return data.data.map((m) => m.id.split('/')[1]).sort(sortFunc(provider))
			default:
				return data.data.map((m) => m.id).sort(sortFunc(provider))
		}
	}

	return data?.data.map((m) => m.id) ?? []
}

// Thinking counts toward max_tokens, so a model outside the table that is asked to
// reason gets more room than the plain fallback. A host rejects a budget above the
// model's cap, so the reasoning fallback must stay within the cap of every model it
// reaches (true of every reasoning model OpenRouter serves outside the table). Custom
// AI never gets it: the registry does not know its models, and the per-model override
// is its way to a larger budget.
const FALLBACK_MAX_TOKENS = 8192
const REASONING_FALLBACK_MAX_TOKENS = 32768

/**
 * The output budget a request sends when the workspace sets no override. `reasoningEffort`
 * is the effort the request carries, as `resolveRequestReasoning` resolves it.
 */
export function getModelMaxTokens(
	provider: AIProvider,
	model: string,
	reasoningEffort?: ReasoningEffort
): number {
	const bareModel = stripLegacyThinkingSuffix(model)
	return (
		getKnownModelMaxOutputTokens(provider, bareModel) ??
		(requestsReasoning(provider, bareModel, reasoningEffort)
			? REASONING_FALLBACK_MAX_TOKENS
			: FALLBACK_MAX_TOKENS)
	)
}

// Resolves the completion token cap for a model: the workspace's per-model
// override when set, otherwise the built-in default. Shared by the OpenAI and
// Anthropic request paths so both honor the same limit. `cap` bounds the result
// (used by short metadata completions, see METADATA_MAX_TOKENS) — a hard ceiling
// that wins over both the workspace override and the default.
function resolveMaxTokens(
	modelProvider: AIProviderModel,
	cap?: number,
	reasoningEffort?: ReasoningEffort,
	info?: CopilotInfo
): number {
	const defaultMaxTokens = getModelMaxTokens(
		modelProvider.provider,
		modelProvider.model,
		reasoningEffort
	)
	const modelKey = `${modelProvider.provider}:${modelProvider.model}`
	let customMaxTokensStore: Record<string, number> | undefined
	try {
		customMaxTokensStore = (info ?? get(copilotInfo))?.maxTokensPerModel
	} catch {
		// copilotInfo store may not be initialized in vitest
	}
	const resolved = customMaxTokensStore?.[modelKey] ?? defaultMaxTokens
	return cap !== undefined ? Math.min(resolved, cap) : resolved
}

// Token cap for metadata completions (session titles, cron/predicate/step-input
// generation). These outputs are short, and the Anthropic SDK refuses a
// non-streaming request whose max_tokens implies a >10-minute worst case
// (60min × max_tokens / 128000): the model defaults (sonnet/haiku 64000, opus
// 32000) all trip it. Capping keeps every provider's metadata call non-streaming.
export const METADATA_MAX_TOKENS = 4096

function getModelSpecificConfig(
	modelProvider: AIProviderModel,
	tools?: OpenAI.Chat.Completions.ChatCompletionTool[],
	maxTokensCap?: number,
	reasoningEffort?: ReasoningEffort,
	info?: CopilotInfo
) {
	const maxTokens = resolveMaxTokens(modelProvider, maxTokensCap, reasoningEffort, info)
	if (
		(modelProvider.provider === 'openai' ||
			modelProvider.provider === 'azure_openai' ||
			modelProvider.provider === 'azure_foundry') &&
		requiresMaxCompletionTokens(modelProvider.model)
	) {
		return {
			model: modelProvider.model,
			...(tools && tools.length > 0 ? { tools } : {}),
			max_completion_tokens: maxTokens
		}
	} else {
		return {
			model: modelProvider.model,
			...(tools && tools.length > 0 ? { tools } : {}),
			max_tokens: maxTokens
		}
	}
}

const EPHEMERAL_CACHE_CONTROL = { type: 'ephemeral' } as const

// Returns a copy carrying a cache breakpoint on its last text part. The message objects
// are the live chat history and are also replayed through the Anthropic path, so they
// must not be mutated. Parts other than text (images) are left alone: only text blocks
// are documented to carry the field over the OpenAI-compatible surface.
function withCacheBreakpoint(message: ChatCompletionMessageParam): ChatCompletionMessageParam {
	const content = message.content
	if (typeof content === 'string') {
		if (!content) return message
		return {
			...message,
			// `cache_control` is an OpenRouter passthrough field, absent from the OpenAI types.
			content: [{ type: 'text', text: content, cache_control: EPHEMERAL_CACHE_CONTROL } as any]
		} as ChatCompletionMessageParam
	}
	if (!Array.isArray(content)) return message
	let last = -1
	for (let i = content.length - 1; i >= 0; i--) {
		if ((content[i] as { type?: string }).type === 'text') {
			last = i
			break
		}
	}
	if (last < 0) return message
	return {
		...message,
		content: content.map((part, i) =>
			i === last ? { ...part, cache_control: EPHEMERAL_CACHE_CONTROL } : part
		)
	} as ChatCompletionMessageParam
}

// Anthropic caches the whole prefix up to a breakpoint, ordered tools -> system ->
// messages, so the one on the system message also covers the tool definitions, by far
// the largest static block of a chat request. The second covers the settled conversation
// up to the newest user turn. Tool results appended after it inside an agent loop stay
// outside the cached prefix: reaching those needs a breakpoint on a `tool` message, and
// OpenRouter documents the field on text content blocks only. Two of a budget of four.
function withOpenRouterCacheBreakpoints(
	messages: ChatCompletionMessageParam[]
): ChatCompletionMessageParam[] {
	const prepared = [...messages]
	const system = prepared.findIndex((m) => m.role === 'system')
	if (system >= 0) prepared[system] = withCacheBreakpoint(prepared[system])
	for (let i = prepared.length - 1; i > system; i--) {
		if (prepared[i].role === 'user') {
			prepared[i] = withCacheBreakpoint(prepared[i])
			break
		}
	}
	return prepared
}

function prepareMessages(
	aiProvider: AIProvider,
	messages: ChatCompletionMessageParam[],
	{ model, promptCaching }: { model: string; promptCaching?: boolean }
) {
	if (promptCaching && usesOpenRouterPromptCaching(aiProvider, model)) {
		return withOpenRouterCacheBreakpoints(messages)
	}
	switch (aiProvider) {
		case 'googleai':
			// system messages are not supported by gemini
			const systemMessage = messages.find((m) => m.role === 'system')
			if (systemMessage) {
				messages.shift()
				const startMessages: ChatCompletionMessageParam[] = [
					{
						role: 'user',
						content: 'System prompt: ' + (systemMessage.content as string)
					},
					{
						role: 'assistant',
						content: 'Understood'
					}
				]
				messages = [...startMessages, ...messages]
			}
			return messages
		default:
			return messages
	}
}

const DEFAULT_COMPLETION_CONFIG: ChatCompletionCreateParams = {
	model: '',
	messages: []
}

export const PROVIDER_COMPLETION_CONFIG_MAP: Record<ChatAIProvider, ChatCompletionCreateParams> = {
	openai: DEFAULT_COMPLETION_CONFIG,
	azure_openai: DEFAULT_COMPLETION_CONFIG,
	azure_foundry: DEFAULT_COMPLETION_CONFIG,
	groq: DEFAULT_COMPLETION_CONFIG,
	openrouter: DEFAULT_COMPLETION_CONFIG,
	togetherai: DEFAULT_COMPLETION_CONFIG,
	deepseek: DEFAULT_COMPLETION_CONFIG,
	customai: DEFAULT_COMPLETION_CONFIG,
	googleai: DEFAULT_COMPLETION_CONFIG,
	mistral: DEFAULT_COMPLETION_CONFIG,
	anthropic: DEFAULT_COMPLETION_CONFIG,
	aws_bedrock: DEFAULT_COMPLETION_CONFIG
} as const

export function getAiProxyBaseURL(workspace?: string): string {
	return workspace
		? location.origin + OpenAPI.BASE + apiPath`/w/${workspace}/ai/proxy`
		: `${location.origin}${OpenAPI.BASE}/ai/proxy`
}

export function createOpenAIProxyClient(baseURL: string): OpenAI {
	return new OpenAI({
		baseURL,
		apiKey: 'fake-key',
		defaultHeaders: {
			Authorization: OpenAPI.TOKEN ? `Bearer ${OpenAPI.TOKEN}` : ''
		},
		dangerouslyAllowBrowser: true
	})
}

export function createAnthropicProxyClient(baseURL: string): Anthropic {
	return new Anthropic({
		baseURL,
		apiKey: 'fake-key',
		dangerouslyAllowBrowser: true,
		defaultHeaders: OpenAPI.TOKEN ? { Authorization: `Bearer ${OpenAPI.TOKEN}` } : undefined
	})
}

class WorkspacedAIClients {
	private openaiClient: { client: OpenAI; generation: number } | undefined
	private anthropicClient: { client: Anthropic; generation: number } | undefined

	init(workspace: string) {
		setAiClientWorkspace(workspace)
	}

	createOpenaiClient(workspace: string): OpenAI {
		return createOpenAIProxyClient(getAiProxyBaseURL(workspace))
	}

	createAnthropicClient(workspace: string): Anthropic {
		return createAnthropicProxyClient(getAiProxyBaseURL(workspace))
	}

	getOpenaiClient(): OpenAI {
		const { workspace, generation } = aiClientWorkspace()
		if (!workspace) {
			throw new Error('OpenAI not initialized')
		}
		if (this.openaiClient?.generation !== generation) {
			this.openaiClient = { client: this.createOpenaiClient(workspace), generation }
		}
		return this.openaiClient.client
	}

	getAnthropicClient(): Anthropic {
		const { workspace, generation } = aiClientWorkspace()
		if (!workspace) {
			throw new Error('Anthropic not initialized')
		}
		if (this.anthropicClient?.generation !== generation) {
			this.anthropicClient = { client: this.createAnthropicClient(workspace), generation }
		}
		return this.anthropicClient.client
	}
}

export const workspaceAIClients = new WorkspacedAIClients()

interface TestedCredential {
	apiKey?: string
	resourcePath?: string
	resourceValue?: Record<string, any>
}

/** The header naming the credential under test; a resource wins over a bare key. */
export function testedCredentialHeaders({
	apiKey,
	resourcePath,
	resourceValue
}: TestedCredential): Record<string, string> {
	if (resourceValue) {
		// Header values must be ASCII, the resource may not be.
		return { 'X-Resource-Value': encodeURIComponent(JSON.stringify(resourceValue)) }
	} else if (resourcePath) {
		return { 'X-Resource-Path': resourcePath }
	} else if (apiKey) {
		return { 'X-API-Key': apiKey }
	}
	return {}
}

/** A bare key has no workspace resource behind it, so it goes through the global proxy. */
export function usesGlobalAiProxy({ apiKey, resourcePath, resourceValue }: TestedCredential) {
	return !!apiKey && !resourcePath && !resourceValue
}

export async function testKey({
	apiKey,
	workspace,
	resourcePath,
	resourceValue,
	model,
	abortController,
	messages,
	aiProvider
}: {
	apiKey?: string
	workspace?: string
	resourcePath?: string
	resourceValue?: Record<string, any>
	model: string | undefined
	messages: ChatCompletionMessageParam[]
	abortController: AbortController
	aiProvider: AIProvider
}) {
	if (!apiKey && !resourcePath && !resourceValue) {
		throw new Error('API key, resource path or resource value is required')
	}
	const modelToTest = model ?? AI_PROVIDERS[aiProvider].defaultModels[0]

	if (!modelToTest) {
		throw new Error('Missing a model to test')
	}

	// getNonStreamingCompletion routes Anthropic-Messages-API models (native
	// Anthropic and Claude on Azure Foundry) through the Anthropic SDK and
	// everything else through OpenAI chat completions, so the test exercises the
	// same request shape the feature actually sends. The cap keeps max_tokens
	// under the Anthropic SDK's non-streaming pre-flight limit (~21k tokens),
	// which would otherwise reject the request before it is sent.
	await getNonStreamingCompletion(messages, abortController, {
		apiKey,
		workspace,
		resourcePath,
		resourceValue,
		forceModelProvider: {
			model: modelToTest,
			provider: aiProvider
		},
		maxTokensCap: METADATA_MAX_TOKENS
	})
}

// Providers served through the Anthropic Messages API (native Anthropic, and
// Claude deployments on Azure Foundry) require the Anthropic SDK request shape:
// OpenAI chat-completions requests fail against them because the proxy forwards
// the body verbatim and, for Foundry, rewrites the URL to the /anthropic/v1
// surface that only serves /messages. This centralizes the client/header/message
// setup so every completion entry point routes them the same way the chat does.
interface AnthropicCompletionParams {
	messages: ChatCompletionMessageParam[]
	modelProvider: AIProviderModel
	abortController: AbortController
	apiKey?: string
	workspace?: string
	resourcePath?: string
	resourceValue?: Record<string, any>
	maxTokensCap?: number
	reasoningEffort?: ReasoningEffort
	info?: CopilotInfo
}

function buildAnthropicProxyRequest({
	messages,
	modelProvider,
	apiKey,
	workspace,
	resourcePath,
	resourceValue,
	maxTokensCap,
	reasoningEffort,
	info
}: Omit<AnthropicCompletionParams, 'abortController'>) {
	const { system, messages: anthropicMessages } = convertOpenAIToAnthropicMessages(messages)

	// X-Provider must be the real provider (e.g. azure_foundry) so the backend
	// resolves the right credentials and Anthropic URL.
	const headers: Record<string, string> = {
		'X-Provider': modelProvider.provider,
		'anthropic-version': '2023-06-01',
		...testedCredentialHeaders({ apiKey, resourcePath, resourceValue })
	}

	const client = usesGlobalAiProxy({ apiKey, resourcePath, resourceValue })
		? createAnthropicProxyClient(getAiProxyBaseURL())
		: workspace
			? workspaceAIClients.createAnthropicClient(workspace)
			: workspaceAIClients.getAnthropicClient()

	const body = applyReasoningToConfig(
		{
			model: modelProvider.model,
			max_tokens: resolveMaxTokens(modelProvider, maxTokensCap, reasoningEffort, info),
			messages: anthropicMessages,
			...(system && { system })
		},
		'anthropic',
		reasoningEffort
	)

	return { client, headers, body }
}

async function getAnthropicNonStreamingCompletion({
	abortController,
	...params
}: AnthropicCompletionParams): Promise<string> {
	const { client, headers, body } = buildAnthropicProxyRequest(params)

	const message = await client.messages.create(body, {
		signal: abortController.signal,
		headers
	})

	return message.content.map((block) => (block.type === 'text' ? block.text : '')).join('')
}

// Adapts an Anthropic Messages stream into the OpenAI ChatCompletionChunk shape
// the completion consumers already iterate, so they need no Anthropic-specific
// handling. Only text deltas are surfaced (these paths don't use tool calls).
function getAnthropicStreamingCompletion({
	abortController,
	...params
}: AnthropicCompletionParams): Stream<ChatCompletionChunk> {
	const { client, headers, body } = buildAnthropicProxyRequest(params)

	const stream = client.messages.stream(body, {
		signal: abortController.signal,
		headers
	})

	async function* toOpenAIChunks(): AsyncGenerator<ChatCompletionChunk> {
		for await (const event of stream) {
			if (event.type === 'content_block_delta' && event.delta.type === 'text_delta') {
				yield {
					id: '',
					object: 'chat.completion.chunk',
					created: 0,
					model: params.modelProvider.model,
					choices: [{ index: 0, delta: { content: event.delta.text }, finish_reason: null }]
				}
			} else if (event.type === 'message_delta' && event.delta.stop_reason) {
				yield {
					id: '',
					object: 'chat.completion.chunk',
					created: 0,
					model: params.modelProvider.model,
					choices: [
						{
							index: 0,
							delta: {},
							finish_reason: event.delta.stop_reason === 'max_tokens' ? 'length' : 'stop'
						}
					]
				}
			}
		}
	}

	return toOpenAIChunks() as unknown as Stream<ChatCompletionChunk>
}

interface BaseOptions {
	language: Script['language'] | 'frontend' | 'transformer'
	dbSchema: DBSchema | undefined
	workspace: string
}

interface ScriptGenerationOptions extends BaseOptions {
	description: string
	type: 'gen'
}

interface EditScriptOptions extends BaseOptions {
	description: string
	code: string
	type: 'edit'
}

interface FixScriptOpions extends BaseOptions {
	code: string
	error: string
	type: 'fix'
}

type CopilotOptions = ScriptGenerationOptions | EditScriptOptions | FixScriptOpions

async function getResourceTypes(scriptOptions: CopilotOptions) {
	const elems =
		scriptOptions.type === 'gen' || scriptOptions.type === 'edit' ? [scriptOptions.description] : []

	if (scriptOptions.type === 'edit' || scriptOptions.type === 'fix') {
		const { code } = scriptOptions

		const mainSig =
			scriptOptions.language === 'python3'
				? code.match(/def main\((.*?)\)/s)
				: code.match(/function main\((.*?)\)/s)

		if (mainSig) {
			elems.push(mainSig[1])
		}

		const matches = code.matchAll(/^(?:type|class) ([a-zA-Z0-9_]+)/gm)

		for (const match of matches) {
			elems.push(match[1])
		}
	}

	const resourceTypes = await ResourceService.queryResourceTypes({
		workspace: scriptOptions.workspace,
		text: elems.join(';'),
		limit: 3
	})

	return resourceTypes
}

export async function addResourceTypes(scriptOptions: CopilotOptions, prompt: string) {
	if (['deno', 'bun', 'nativets', 'python3', 'php'].includes(scriptOptions.language)) {
		const resourceTypes = await getResourceTypes(scriptOptions)
		const resourceTypesText = formatResourceTypes(
			resourceTypes,
			['deno', 'bun', 'nativets'].includes(scriptOptions.language)
				? 'typescript'
				: (scriptOptions.language as 'python3' | 'php')
		)
		prompt = prompt.replace('{resourceTypes}', resourceTypesText)
	}
	return prompt
}

export const MAX_SCHEMA_LENGTH = 100000 * 3.5

export function addThousandsSeparator(n: number) {
	return n.toFixed().replace(/\B(?=(\d{3})+(?!\d))/g, "'")
}

export function stringifySchema(dbSchema: Omit<SQLSchema, 'stringified'>): string {
	const { schema, lang } = dbSchema
	let smallerSchema: {
		[schemaKey: string]: {
			[tableKey: string]: Array<[string, string, boolean, string?]>
		}
	} = {}
	for (const schemaKey in schema) {
		smallerSchema[schemaKey] = {}
		for (const tableKey in schema[schemaKey]) {
			smallerSchema[schemaKey][tableKey] = []
			for (const colKey in schema[schemaKey][tableKey]) {
				const col = schema[schemaKey][tableKey][colKey]
				const p: [string, string, boolean, string?] = [colKey, col.type, col.required]
				if (col.default) {
					p.push(col.default)
				}
				smallerSchema[schemaKey][tableKey].push(p)
			}
		}
	}

	let finalSchema: typeof smallerSchema | (typeof smallerSchema)['schemaKey'] = smallerSchema
	if (dbSchema.publicOnly) {
		finalSchema = smallerSchema.public || smallerSchema.PUBLIC || smallerSchema.dbo || smallerSchema
	} else if (lang === 'mysql' && Object.keys(smallerSchema).length === 1) {
		finalSchema = smallerSchema[Object.keys(smallerSchema)[0]]
	}
	return JSON.stringify(finalSchema)
}

export async function stringifyGraphqlSchema(schema: unknown): Promise<string> {
	const { buildClientSchema, printSchema } = await import('graphql')
	return printSchema(buildClientSchema(schema as IntrospectionQuery))
}

function addDBSChema(scriptOptions: CopilotOptions, prompt: string) {
	const { dbSchema, language } = scriptOptions
	if (
		dbSchema &&
		['postgresql', 'mysql', 'snowflake', 'bigquery', 'mssql', 'graphql', 'oracledb'].includes(
			language
		) && // make sure we are using a SQL/query language
		language === dbSchema.lang // make sure we are using the same language as the schema
	) {
		let { stringified } = dbSchema
		if (dbSchema.lang === 'graphql') {
			if (stringified.length > MAX_SCHEMA_LENGTH) {
				stringified = stringified.slice(0, MAX_SCHEMA_LENGTH) + '...'
			}
			prompt = prompt + '\nHere is the GraphQL schema: <schema>\n' + stringified + '\n</schema>'
		} else {
			if (stringified.length > MAX_SCHEMA_LENGTH) {
				stringified = stringified.slice(0, MAX_SCHEMA_LENGTH) + '...'
			}
			prompt =
				prompt +
				"\nHere's the database schema, each column is in the format [name, type, required, default?]: <dbschema>\n" +
				stringified +
				'\n</dbschema>'
		}
	}
	return prompt
}

async function getPrompts(scriptOptions: CopilotOptions) {
	const promptsConfig = PROMPTS_CONFIGS[scriptOptions.type]
	let prompt = promptsConfig.prompts[scriptOptions.language].prompt
	if (scriptOptions.type !== 'fix') {
		prompt = prompt.replace('{description}', scriptOptions.description)
	}

	if (scriptOptions.type !== 'gen') {
		prompt = prompt.replace('{code}', scriptOptions.code)
	}

	if (scriptOptions.type === 'fix') {
		if (scriptOptions.language === 'frontend') {
			throw new Error('Fixing frontend code is not supported')
		}
		prompt = prompt.replace('{error}', scriptOptions.error)
	}

	prompt = await addResourceTypes(scriptOptions, prompt)

	prompt = addDBSChema(scriptOptions, prompt)

	return { prompt, systemPrompt: promptsConfig.system }
}

const PROMPTS_CONFIGS = {
	fix: FIX_CONFIG,
	edit: EDIT_CONFIG,
	gen: GEN_CONFIG
}

/**
 * Whether a provider can use native web search automatically in the web chat.
 * Azure OpenAI can expose Responses API `web_search` for some deployments, but
 * it is subscription/admin controlled and routes data through Grounding with
 * Bing, so do not silently enable it until there is explicit Azure-specific UI.
 * Providers behind OpenAI-compatible/native-translation proxy paths have no
 * forwardable native web-search tool.
 */
export function providerSupportsWebSearch(provider: AIProvider | undefined): boolean {
	return provider === 'openai' || provider === 'anthropic' || provider === 'deepseek'
}

/**
 * Whether the chat sends this model the provider's own web search. DeepSeek serves it on
 * its Responses API for deepseek-v4-pro only, and every other DeepSeek model accepts the
 * tool and ignores it, so those keep the workspace's search tools instead.
 */
export function modelSupportsWebSearch(provider: AIProvider | undefined, model: string): boolean {
	if (provider === 'deepseek') {
		return /(?:^|\/)deepseek-v4-pro/.test(model.toLowerCase())
	}
	return providerSupportsWebSearch(provider)
}

/** The model a request that names none sends: `info`'s workspace's default when given, else the
 * last pick. */
function modelFor(info: CopilotInfo | undefined): AIProviderModel {
	return info ? resolveModelFor(info, undefined) : getCurrentModel()
}

export function getProviderAndCompletionConfig<K extends boolean>({
	messages,
	stream,
	tools,
	forceModelProvider,
	maxTokensCap,
	promptCaching,
	reasoningEffort,
	info
}: {
	messages: ChatCompletionMessageParam[]
	stream: K
	tools?: OpenAI.Chat.Completions.ChatCompletionTool[]
	forceModelProvider?: AIProviderModel
	maxTokensCap?: number
	// Opt-in: a cache write costs more than an uncached read, so it only pays off where
	// the same prefix is sent again. True for the chat loop, false for one-shot calls.
	promptCaching?: boolean
	// The effort the caller will add with `applyReasoningToConfig`. Only sizes the
	// output budget here: a request that reasons needs room for the thinking.
	reasoningEffort?: ReasoningEffort
	// The AI config of the workspace the request is made for, when it is not the tab's.
	info?: CopilotInfo
}): {
	provider: AIProvider
	config: K extends true
		? ChatCompletionCreateParamsStreaming
		: ChatCompletionCreateParamsNonStreaming
} {
	const modelProvider = forceModelProvider ?? modelFor(info)
	const providerConfig = PROVIDER_COMPLETION_CONFIG_MAP[modelProvider.provider]
	const processedMessages = prepareMessages(modelProvider.provider, messages, {
		model: modelProvider.model,
		promptCaching
	})
	return {
		provider: modelProvider.provider,
		config: {
			...providerConfig,
			...getModelSpecificConfig(modelProvider, tools, maxTokensCap, reasoningEffort, info),
			messages: processedMessages,
			stream
		} as any
	}
}

export async function getNonStreamingCompletion(
	messages: ChatCompletionMessageParam[],
	abortController: AbortController,
	options?: {
		apiKey?: string // testing API KEY using the global ai proxy
		resourcePath?: string // testing resource path passed as a header to the backend proxy
		resourceValue?: Record<string, any> // testing an unsaved resource value, same route
		workspace?: string // use a specific workspace proxy when testing a workspace resource
		forceModelProvider?: AIProviderModel
		maxTokensCap?: number // hard ceiling on output tokens (see METADATA_MAX_TOKENS)
		info?: CopilotInfo // the AI config of `workspace`, when it is not the tab's
	}
) {
	const modelProvider = options?.forceModelProvider ?? modelFor(options?.info)

	if (usesAnthropicMessagesApi(modelProvider.provider, modelProvider.model)) {
		return getAnthropicNonStreamingCompletion({
			messages,
			modelProvider,
			abortController,
			apiKey: options?.apiKey,
			workspace: options?.workspace,
			resourcePath: options?.resourcePath,
			resourceValue: options?.resourceValue,
			maxTokensCap: options?.maxTokensCap,
			info: options?.info
		})
	}

	let response: string | undefined = ''
	const { provider, config } = getProviderAndCompletionConfig({
		messages,
		stream: false,
		forceModelProvider: modelProvider,
		maxTokensCap: options?.maxTokensCap,
		info: options?.info
	})

	// Use Responses API for OpenAI and Azure OpenAI
	if (provider === 'openai' || provider === 'azure_openai') {
		try {
			const response = await getNonStreamingOpenAIResponsesCompletion(messages, abortController, {
				...options,
				forceModelProvider: modelProvider
			})
			return response
		} catch (error) {
			console.error('Error using Responses API:', error)
		}
	}

	const fetchOptions: {
		signal: AbortSignal
		headers: Record<string, string>
	} = {
		signal: abortController.signal,
		headers: {
			'X-Provider': provider
		}
	}
	if (usesGlobalAiProxy(options ?? {}) && provider === 'customai') {
		throw new Error('Cannot test API key for Custom AI, only resource path is supported')
	}
	fetchOptions.headers = { ...fetchOptions.headers, ...testedCredentialHeaders(options ?? {}) }
	const openaiClient = usesGlobalAiProxy(options ?? {})
		? createOpenAIProxyClient(getAiProxyBaseURL())
		: options?.workspace
			? workspaceAIClients.createOpenaiClient(options.workspace)
			: workspaceAIClients.getOpenaiClient()

	const completion = await openaiClient.chat.completions.create(config, fetchOptions)
	response = completion.choices?.[0]?.message.content || ''
	return response
}

/** `target` sends it for that workspace with its config; without one it uses the tab's. */
export async function getNonStreamingMetadataCompletion(
	messages: ChatCompletionMessageParam[],
	abortController: AbortController,
	target?: AiTarget
) {
	return getNonStreamingCompletion(messages, abortController, {
		forceModelProvider: target ? resolveMetadataModelFor(target.info) : getMetadataModel(),
		maxTokensCap: METADATA_MAX_TOKENS,
		workspace: target?.workspace,
		info: target?.info
	})
}

export const FIM_MAX_TOKENS = 256
const FIM_MAX_LINES = 8
export async function getFimCompletion(
	prompt: string,
	suffix: string,
	providerModel: AIProviderModel,
	abortController: AbortController,
	workspace: string = get(workspaceStore)!
): Promise<string | undefined> {
	// The Anthropic Messages API has no fill-in-the-middle endpoint, and Foundry
	// Claude deployments don't expose the OpenAI-compatible completions surface the
	// FIM proxy targets. Skip autocomplete for these models rather than issuing a
	// request that can't succeed.
	if (usesAnthropicMessagesApi(providerModel.provider, providerModel.model)) {
		return undefined
	}

	const fetchOptions: {
		signal: AbortSignal
		headers: Record<string, string>
	} = {
		signal: abortController.signal,
		headers: {
			'X-Provider': providerModel.provider
		}
	}

	const response = await fetch(
		location.origin + OpenAPI.BASE + apiPath`/w/${workspace}/ai/proxy/fim/completions`,
		{
			method: 'POST',
			body: JSON.stringify({
				model: providerModel.model,
				temperature: 0,
				prompt,
				suffix,
				stop: ['\n\n'],
				max_tokens: FIM_MAX_TOKENS
			}),
			...fetchOptions
		}
	)

	const body = await response.json()
	const choice = parseFimCompletionChoice(body, providerModel.provider)

	if (choice?.content !== undefined) {
		let lines = choice.content.split('\n')

		// If finish_reason is 'length', remove the last line
		if (choice.finish_reason === 'length') {
			if (lines.length > 1) {
				lines = lines.slice(0, -1)
			} else {
				lines = []
			}
		}

		lines = lines.slice(0, FIM_MAX_LINES)

		return lines.join('\n')
	} else {
		return undefined
	}
}

// A streamed OpenAI-compatible response carries no usage at all unless the request
// asks for it, so a provider missing from this set reports zero tokens — no context
// gauge, no cost. `stream_options.include_usage` is part of the OpenAI streaming
// spec and these providers document supporting it; `customai` is deliberately absent
// because it points at an arbitrary endpoint that may reject the field outright.
const STREAM_USAGE_PROVIDERS = new Set<AIProvider>([
	'openai',
	'azure_openai',
	'azure_foundry',
	'googleai',
	'openrouter',
	'groq',
	'deepseek',
	'mistral',
	'togetherai'
])

export async function getCompletion(
	messages: ChatCompletionMessageParam[],
	abortController: AbortController,
	tools?: OpenAI.Chat.Completions.ChatCompletionTool[],
	options?: {
		forceCompletions?: boolean
		forceModelProvider?: AIProviderModel
		openaiClient?: OpenAI
		reasoningEffort?: string
		promptCaching?: boolean
		maxTokensCap?: number
		// Send for this workspace, with its AI config, rather than the tab's.
		workspace?: string
		info?: CopilotInfo
	}
): Promise<Stream<ChatCompletionChunk>> {
	const modelProvider = options?.forceModelProvider ?? modelFor(options?.info)

	if (usesAnthropicMessagesApi(modelProvider.provider, modelProvider.model)) {
		return getAnthropicStreamingCompletion({
			messages,
			modelProvider,
			abortController,
			maxTokensCap: options?.maxTokensCap,
			reasoningEffort: options?.reasoningEffort,
			workspace: options?.workspace,
			info: options?.info
		})
	}

	const openaiClient =
		options?.openaiClient ??
		(options?.workspace ? workspaceAIClients.createOpenaiClient(options.workspace) : undefined)
	const { provider, config } = getProviderAndCompletionConfig({
		messages,
		stream: true,
		tools,
		forceModelProvider: modelProvider,
		maxTokensCap: options?.maxTokensCap,
		promptCaching: options?.promptCaching,
		reasoningEffort: options?.reasoningEffort,
		info: options?.info
	})

	if (usesOpenAIResponsesApi(provider, modelProvider.model) && !options?.forceCompletions) {
		try {
			const stream = getOpenAIResponsesCompletionStream(messages, abortController, tools, {
				forceModelProvider: modelProvider,
				openaiClient,
				reasoningEffort: options?.reasoningEffort,
				maxTokensCap: options?.maxTokensCap,
				info: options?.info
			}) as any
			return stream
		} catch (error) {
			console.error('Error using Responses API:', error)
		}
	}

	// Use Completions API for other providers
	const client = openaiClient ?? workspaceAIClients.getOpenaiClient()
	// gpt-5.5+ refuse function tools here unless reasoning is off, so the Responses API
	// fallback turns it off where the model can rather than failing the turn.
	const reasoningEffort =
		tools?.length && completionsRejectsToolsWithReasoning(provider, modelProvider.model)
			? (explicitOffToken(provider, modelProvider.model) ?? options?.reasoningEffort)
			: options?.reasoningEffort
	const completionConfig = applyReasoningToConfig(
		config.stream && STREAM_USAGE_PROVIDERS.has(provider)
			? {
					...config,
					stream_options: {
						...(config.stream_options ?? {}),
						include_usage: true
					},
					// OpenRouter's own extension, on top of stream_options: it returns the
					// credits actually charged next to the token counts, which is the one
					// route by which the chat sees a real cost rather than an estimate.
					...(provider === 'openrouter' ? { usage: { include: true } } : {})
				}
			: config,
		provider === 'deepseek' ? 'deepseek' : provider === 'mistral' ? 'mistral' : 'completions',
		reasoningEffort
	)
	const completion = client.chat.completions.create(completionConfig, {
		signal: abortController.signal,
		headers: {
			'X-Provider': provider
		}
	})
	return completion
}

/**
 * Streams a completion and returns its whole text. For a generation that can run
 * for minutes: a non-streaming request sends no byte until the model is done, so
 * an idle timeout on any hop between the browser and the provider cuts it.
 */
export async function getStreamedCompletionText(
	messages: ChatCompletionMessageParam[],
	abortController: AbortController,
	// `workspace` and `info` send it for that workspace, with its AI config, rather than the tab's.
	options?: Partial<AiTarget> & {
		maxTokensCap?: number
		forceModelProvider?: AIProviderModel
		reasoningEffort?: ReasoningEffort
	}
): Promise<string> {
	const modelProvider = options?.forceModelProvider ?? modelFor(options?.info)
	const drain = async (forceCompletions: boolean) => {
		const stream = await getCompletion(messages, abortController, undefined, {
			forceCompletions,
			forceModelProvider: modelProvider,
			maxTokensCap: options?.maxTokensCap,
			reasoningEffort: options?.reasoningEffort,
			workspace: options?.workspace,
			info: options?.info
		})
		let text = ''
		let finished = false
		for await (const chunk of stream) {
			text += getResponseFromEvent(chunk)
			finished ||= !!chunk.choices?.[0]?.finish_reason
		}
		// The OpenAI SDK ends an aborted stream, and one closed early by a hop in
		// between, without throwing: partial text must not pass for the whole
		// completion.
		abortController.signal.throwIfAborted()
		if (!finished) {
			throw new Error('The completion stream ended before the model finished')
		}
		return text
	}

	try {
		return await drain(false)
	} catch (error) {
		// The Responses API stream only fails once iterated, so the fallback to
		// chat completions for a deployment that doesn't serve it lives here.
		const { provider, model } = modelProvider
		if (abortController.signal.aborted || !usesOpenAIResponsesApi(provider, model)) {
			throw error
		}
		console.error('Error using Responses API:', error)
		return drain(true)
	}
}

function extractFirstJSON(str: string) {
	let depth = 0,
		i = 0
	// Braces inside string values are not depth changes, so the scan tracks
	// quoting and escaping: otherwise an argument such as {"a": "} "} is cut short.
	let inString = false,
		escaped = false
	for (; i < str.length; i++) {
		const ch = str[i]
		if (inString) {
			if (escaped) escaped = false
			else if (ch === '\\') escaped = true
			else if (ch === '"') inString = false
			continue
		}
		if (ch === '"') inString = true
		else if (ch === '{') depth++
		else if (ch === '}' && --depth === 0) break
	}
	return str.slice(0, i + 1)
}

export async function parseOpenAICompletion(
	completion: Stream<ChatCompletionChunk>,
	callbacks: ToolCallbacks & {
		onNewToken: (token: string) => void
		onMessageEnd: () => void
	},
	messages: ChatCompletionMessageParam[],
	addedMessages: ChatCompletionMessageParam[],
	tools: Tool<any>[],
	helpers: any,
	_abortController?: AbortController, // unused, for signature compatibility with parseAnthropicCompletion
	options?: {
		workspace?: string
		provider?: string
		onTokenUsage?: (usage: ChatTokenUsage) => void
		live?: LiveToolSet
	}
): Promise<{ shouldContinue: boolean; tokenUsage: ChatTokenUsage }> {
	const finalToolCalls: Record<number, ChatCompletionChunk.Choice.Delta.ToolCall> = {}
	// The tool call currently receiving argument deltas; when the stream moves on
	// to the next call, the previous one is demoted to queued.
	let streamingToolCallId: string | undefined = undefined
	let malformedFunctionCallError = false
	let hitOutputTokenLimit = false
	let tokenUsage = emptyChatTokenUsage()

	let answer = ''
	let assistantContent = ''
	let reasoningContent = ''
	let hasReasoningContent = false
	for await (const chunk of completion) {
		if ('usage' in chunk && chunk.usage) {
			tokenUsage = openAICompletionsUsageToChatTokenUsage(chunk.usage)
		}
		if (!('choices' in chunk && chunk.choices.length > 0 && 'delta' in chunk.choices[0])) {
			continue
		}
		const c = chunk as ChatCompletionChunk
		const choice = c.choices[0]
		const delta = choice.delta

		// Check for malformed function call error (e.g. from Gemini models)
		const finishReason = choice.finish_reason
		if (
			finishReason &&
			typeof finishReason === 'string' &&
			finishReason.includes('MALFORMED_FUNCTION_CALL')
		) {
			malformedFunctionCallError = true
		}
		if (finishReason === 'length') {
			hitOutputTokenLimit = true
		}

		// Mistral nests reasoning inside structured content parts; split them out
		// so a content delta never leaks "[object Object]" into the answer.
		const structured = splitContentDelta(delta.content)
		const reasoningDelta = getReasoningContentDelta(delta)
		const reasoningText =
			(typeof reasoningDelta === 'string' ? reasoningDelta : '') + structured.reasoning
		if (typeof reasoningDelta === 'string' || structured.reasoning) {
			hasReasoningContent = true
			reasoningContent += reasoningText
			callbacks.onReasoningDelta?.(reasoningText)
		}

		const contentDelta = structured.text
		if (contentDelta) {
			answer += contentDelta
			assistantContent += contentDelta
			callbacks.onNewToken(contentDelta)
		}
		const toolCalls = delta.tool_calls || []
		if (toolCalls.length > 0 && answer) {
			// if tool calls are present but we have some textual content already, we need to display it to the user first
			callbacks.onMessageEnd()
			answer = ''
		}
		for (let i = 0; i < toolCalls.length; i++) {
			const toolCall = toolCalls[i]
			// Gemini models are missing the index field
			if (
				toolCall.index === undefined ||
				(typeof toolCall.index === 'string' && toolCall.index === '')
			) {
				toolCall.index = i
			}
			// Gemini models are missing the id field
			if (toolCall.id === undefined || (typeof toolCall.id === 'string' && toolCall.id === '')) {
				toolCall.id = generateRandomString()
			}
			const { index } = toolCall
			let finalToolCall = finalToolCalls[index]
			if (!finalToolCall) {
				finalToolCalls[index] = toolCall
			} else {
				if (toolCall.function?.arguments) {
					if (!finalToolCall.function) {
						finalToolCall.function = toolCall.function
					} else {
						finalToolCall.function.arguments =
							(finalToolCall.function.arguments ?? '') + toolCall.function.arguments
						// Make sure we only have one JSON object, else for Gemini models it sometimes results in two JSON objects
						finalToolCall.function.arguments = extractFirstJSON(
							finalToolCall.function.arguments || '{}'
						)
					}
				}
			}
			finalToolCall = finalToolCalls[index]
			if (finalToolCall?.function) {
				const {
					function: { name: funcName },
					id: toolCallId
				} = finalToolCall
				if (funcName && toolCallId) {
					if (streamingToolCallId !== undefined && streamingToolCallId !== toolCallId) {
						const previous = Object.values(finalToolCalls).find(
							(tc) => tc.id === streamingToolCallId
						)
						callbacks.setToolStatus(
							streamingToolCallId,
							queuedToolStatus(tools, previous?.function?.name ?? '', previous?.function?.arguments)
						)
					}
					streamingToolCallId = toolCallId
					const tool = tools.find((t) => t.def.function.name === funcName)

					const shouldStream = tool?.streamArguments ?? false
					const accumulatedArgs = finalToolCall.function.arguments
					let parameters: any = undefined
					if (accumulatedArgs) {
						try {
							parameters = JSON.parse(accumulatedArgs)
						} catch {
							parameters = accumulatedArgs
						}
					}

					// Display tool call with streaming parameters if enabled. isQueued is
					// cleared explicitly: a provider may interleave deltas of parallel
					// calls, re-promoting a call that was already demoted to queued.
					callbacks.setToolStatus(toolCallId, {
						isLoading: true,
						isQueued: false,
						content: tool?.streamingLabel ?? `Preparing ${funcName}...`,
						toolName: funcName,
						isStreamingArguments: shouldStream,
						showFade: tool?.showFade,
						showDetails: tool?.showDetails,
						autoCollapseDetails: tool?.autoCollapseDetails,
						parameters: parameters
					})
				}
			}
		}
	}

	const toolCalls = Object.values(finalToolCalls).filter(
		(toolCall) => toolCall.id !== undefined && toolCall.function?.arguments !== undefined
	) as ChatCompletionMessageFunctionToolCall[]

	if (answer && toolCalls.length === 0) {
		const toAdd = buildAssistantTextMessage(answer)
		addedMessages.push(toAdd)
		messages.push(toAdd)
	}

	callbacks.onMessageEnd()

	options?.onTokenUsage?.(tokenUsage)
	// Stream over: every parsed call is queued until its turn in processToolCall.
	for (const toolCall of Object.values(finalToolCalls)) {
		if (toolCall.id) {
			callbacks.setToolStatus(
				toolCall.id,
				queuedToolStatus(tools, toolCall.function?.name ?? '', toolCall.function?.arguments)
			)
		}
	}

	if (toolCalls.length > 0) {
		const invalidToolCallIds = new Set(
			toolCalls.filter((t) => !hasValidToolCallArguments(t.function.arguments)).map((t) => t.id)
		)
		const normalizedToolCalls = toolCalls.map((t) => ({
			...t,
			function: {
				...t.function,
				arguments: invalidToolCallIds.has(t.id) ? '{}' : t.function.arguments || '{}'
			}
		}))
		const toAdd = buildAssistantToolCallMessage({
			content: assistantContent,
			reasoning: {
				hasReasoningContent,
				reasoningContent
			},
			toolCalls: normalizedToolCalls,
			provider: options?.provider
		})
		messages.push(toAdd)
		addedMessages.push(toAdd)
		for (const toolCall of toolCalls) {
			if (invalidToolCallIds.has(toolCall.id)) {
				callbacks.setToolStatus(toolCall.id, {
					isLoading: false,
					isQueued: false,
					isStreamingArguments: false,
					error: 'Tool call arguments were invalid or truncated'
				})
				const messageToAdd = {
					role: 'tool' as const,
					tool_call_id: toolCall.id,
					content:
						'The tool call arguments were invalid or truncated JSON, so the tool was NOT executed. Retry the call; if the arguments were long, split the work into several smaller calls.'
				}
				messages.push(messageToAdd)
				addedMessages.push(messageToAdd)
				continue
			}
			const messageToAdd = await processToolCall({
				tools,
				toolCall,
				helpers,
				toolCallbacks: callbacks,
				workspace: options?.workspace,
				messages,
				live: options?.live,
				turnCalls: toolCalls.filter((c) => !invalidToolCallIds.has(c.id))
			})
			messages.push(messageToAdd)
			addedMessages.push(messageToAdd)
		}
		appendPendingToolImages(messages, addedMessages, callbacks)
	} else if (malformedFunctionCallError) {
		// Malformed function call with no tool calls - create artificial tool call to inform AI
		const fakeToolCallId = generateRandomString()

		// Show error status to user
		callbacks.setToolStatus(fakeToolCallId, {
			isLoading: false,
			content: 'Malformed function call',
			error: 'Invalid input given to function call',
			toolName: 'unknown'
		})

		// Add assistant message with fake tool call
		const assistantMessage = {
			role: 'assistant' as const,
			tool_calls: [
				{
					id: fakeToolCallId,
					type: 'function' as const,
					function: {
						name: 'unknown',
						arguments: '{}'
					}
				}
			]
		}
		messages.push(assistantMessage)
		addedMessages.push(assistantMessage)

		// Add tool response telling AI to retry
		const toolResponse = {
			role: 'tool' as const,
			tool_call_id: fakeToolCallId,
			content: 'Invalid input given to function call, MUST TRY WITH SIMPLER ARGUMENTS'
		}
		messages.push(toolResponse)
		addedMessages.push(toolResponse)
	} else if (hitOutputTokenLimit) {
		throw new OutputTokenLimitError()
	} else {
		return { shouldContinue: false, tokenUsage }
	}
	return { shouldContinue: true, tokenUsage }
}

export function getResponseFromEvent(part: OpenAI.Chat.Completions.ChatCompletionChunk): string {
	return splitContentDelta(part.choices?.[0]?.delta?.content).text
}

export async function copilot(
	scriptOptions: CopilotOptions,
	generatedCode: Writable<string>,
	abortController: AbortController,
	options?: { forceModelProvider?: ReasoningProviderModel; generatedExplanation?: Writable<string> }
) {
	const { forceModelProvider, generatedExplanation } = options ?? {}
	const { prompt, systemPrompt } = await getPrompts(scriptOptions)

	const completion = await getCompletion(
		[
			{
				role: 'system',
				content: systemPrompt
			},
			{
				role: 'user',
				content: prompt
			}
		],
		abortController,
		undefined,
		{
			forceModelProvider,
			reasoningEffort: forceModelProvider && resolveRequestReasoning(forceModelProvider)
		}
	)

	let response = ''
	let code = ''
	for await (const part of completion) {
		response += getResponseFromEvent(part)
		let match = response.match(/```[a-zA-Z]+\n([\s\S]*?)\n```/)

		if (match) {
			// if we have a full code block
			code = match[1]
			generatedCode.set(code)

			if (scriptOptions.type === 'fix') {
				//  in fix mode, check for explanation
				let explanationMatch = response.match(/<explanation>([\s\S]+)<\/explanation>/)

				if (explanationMatch) {
					const explanation = explanationMatch[1].trim()
					generatedExplanation?.set(explanation)
					break
				}

				explanationMatch = response.match(/<explanation>([\s\S]+)/)

				if (!explanationMatch) {
					continue
				}

				const explanation = explanationMatch[1].replace(/<\/?e?x?p?l?a?n?a?t?i?o?n?>?$/, '').trim()

				generatedExplanation?.set(explanation)

				continue
			} else {
				// otherwise stop generating
				break
			}
		}

		// partial code block, keep going
		match = response.match(/```[a-zA-Z]+\n([\s\S]*)/)

		if (!match) {
			continue
		}

		code = match[1]
		if (!code.endsWith('`')) {
			// skip displaying if possible that part of three ticks (end of code block)s
			generatedCode.set(code)
		}
	}
	// See `getStreamedCompletionText`: an aborted stream ends without throwing.
	abortController.signal.throwIfAborted()

	// make sure we display the latest and complete code
	generatedCode.set(code)

	if (code.length === 0) {
		throw new Error('No code block found')
	}

	return code
}
