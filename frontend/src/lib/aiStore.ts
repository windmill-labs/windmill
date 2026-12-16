// Keep this module a leaf: it holds AI model *state* only, and must not import the AI
// client (`components/copilot/lib`) or anything under `components/copilot/chat` — those
// import aiStore back, and such a cycle crashes the app once the bundler splits it across
// chunks (docs/frontend-import-cycles.md; the build fails on the chunk cycle, not on this).
import { untrack } from 'svelte'
import { writable, get } from 'svelte/store'
import { SvelteMap, SvelteSet } from 'svelte/reactivity'
import {
	type AIProviderModel,
	type AIProvider,
	type AIConfig,
	type AIWebSearchConfig,
	type FreeTierInfo,
	type ModelPriceOverride,
	WorkspaceService
} from './gen'
import {
	AI_REVIEW_MODEL_SETTING_NAME,
	AI_REVIEW_PROVIDER_SETTING_NAME,
	AI_REVIEW_REASONING_SETTING_NAME,
	aiUserDisabled,
	COPILOT_SESSION_MODEL_SETTING_NAME,
	COPILOT_SESSION_PROVIDER_SETTING_NAME,
	COPILOT_SESSION_REASONING_SETTING_NAME,
	SCRIPT_GEN_MODEL_SETTING_NAME,
	SCRIPT_GEN_PROVIDER_SETTING_NAME,
	SCRIPT_GEN_REASONING_SETTING_NAME
} from './stores'
import { getLocalSetting, storeLocalSetting } from './utils'
import { migrateLegacyLocalStorage, scopedKey } from './userScopedStorage'
import {
	type CustomAiReasoningLevels,
	type ReasoningProviderModel,
	stripLegacyThinkingSuffix
} from './components/copilot/reasoningRegistry'

const USER_CUSTOM_PROMPTS_KEY = 'userCustomAIPrompts'

type PickSettings = { model: string; provider: string; reasoning: string }

const LAST_PICK_SETTINGS: PickSettings = {
	model: COPILOT_SESSION_MODEL_SETTING_NAME,
	provider: COPILOT_SESSION_PROVIDER_SETTING_NAME,
	reasoning: COPILOT_SESSION_REASONING_SETTING_NAME
}
const SCRIPT_GEN_PICK_SETTINGS: PickSettings = {
	model: SCRIPT_GEN_MODEL_SETTING_NAME,
	provider: SCRIPT_GEN_PROVIDER_SETTING_NAME,
	reasoning: SCRIPT_GEN_REASONING_SETTING_NAME
}
const AI_REVIEW_PICK_SETTINGS: PickSettings = {
	model: AI_REVIEW_MODEL_SETTING_NAME,
	provider: AI_REVIEW_PROVIDER_SETTING_NAME,
	reasoning: AI_REVIEW_REASONING_SETTING_NAME
}

function readStoredPick(settings: PickSettings): ReasoningProviderModel | undefined {
	const model = getLocalSetting(settings.model)
	const provider = getLocalSetting(settings.provider)
	const reasoning = getLocalSetting(settings.reasoning)
	if (!model || !provider) return undefined
	return {
		// Strip the deprecated /thinking suffix on read; the default effort
		// (resolved later) restores reasoning for migrated selections.
		model: stripLegacyThinkingSuffix(model),
		provider: provider as AIProvider,
		...(reasoning ? { reasoning } : {})
	}
}

function storePick(settings: PickSettings, pick: ReasoningProviderModel) {
	storeLocalSetting(settings.model, pick.model)
	storeLocalSetting(settings.provider, pick.provider)
	storeLocalSetting(settings.reasoning, pick.reasoning)
}

export const copilotSessionModel = writable(readStoredPick(LAST_PICK_SETTINGS))

// Script generation's own pick, which neither follows nor sets the last pick.
export const scriptGenModel = writable(readStoredPick(SCRIPT_GEN_PICK_SETTINGS))

// AI review's own pick outside a session; inside one, a review starts on the session's model.
export const aiReviewModel = writable(readStoredPick(AI_REVIEW_PICK_SETTINGS))

export type CopilotInfo = {
	enabled: boolean
	// The workspace hid the assistant (`ai_config.copilot_disabled`). `enabled` is then false
	// whatever the providers say, and the AI entry points that nudge "configure AI" when
	// `enabled` is off render nothing at all instead.
	workspaceDisabled: boolean
	codeCompletionModel?: AIProviderModel
	defaultModel?: AIProviderModel
	metadataModel?: AIProviderModel
	aiModels: AIProviderModel[]
	customPrompts?: Record<string, string>
	maxTokensPerModel?: Record<string, number>
	/** Context windows per `provider:model`, overriding the built-in window table. */
	contextWindowPerModel?: Record<string, number>
	/** Negotiated rates per `provider:model`, overriding the built-in price table. */
	modelPricing?: Record<string, ModelPriceOverride>
	webSearchEnabledProviders?: Partial<Record<AIProvider, boolean>>
	/** The workspace's search API, which the chat searches through when the model's provider
	 * does not search on its own (`ai_config.web_search`). */
	webSearchBackend?: AIWebSearchConfig['provider']
	// Set only when the workspace has no AI provider of its own and is running on
	// Windmill's free tier. `exhausted` means the grant is spent: there is no model, but
	// that is a different state from "never configured" and the UI must say so.
	freeTier?: FreeTierInfo
	/** Workspace models are turned off for flows and agents, by the workspace or by the instance it runs on
	 *  (`workspace_models_in_flows_disabled`): the proxy refuses every step on `$ai_settings`. */
	workspaceModelsDisabled?: boolean
	/** The reasoning levels the Custom AI resource translates (`custom_ai_reasoning_levels`). */
	customAiReasoningLevels?: CustomAiReasoningLevels
}

export const copilotInfo = writable<CopilotInfo>({
	enabled: false,
	workspaceDisabled: false,
	codeCompletionModel: undefined,
	defaultModel: undefined,
	metadataModel: undefined,
	aiModels: [],
	customPrompts: {},
	maxTokensPerModel: {},
	contextWindowPerModel: {},
	modelPricing: {},
	webSearchEnabledProviders: {}
})

// Each workspace's AI config, read by AI sessions, which send with their own workspace's config
// rather than the tab's. Filled by `loadWorkspaceCopilotInfo`, and by a save with what it returned.
const workspaceCopilotInfos = new SvelteMap<string, CopilotInfo>()
const workspaceLoads = new Map<string, Promise<CopilotInfo>>()
// Workspaces whose last load failed, so what waits on their config can stop waiting.
const failedWorkspaceCopilotInfos = new SvelteSet<string>()
// Bumped by invalidation: a load started before it refetches instead of keeping its answer.
let allWorkspacesVersion = 0
const workspaceVersions = new Map<string, number>()
const versionOf = (workspace: string) =>
	`${allWorkspacesVersion}:${workspaceVersions.get(workspace) ?? 0}`

// Apply the per-user opt-out live: toggling it flips `enabled` without re-fetching.
// Only enable when providers exist (aiModels is populated whenever the config has any).
aiUserDisabled.subscribe((disabled) => {
	const withOptOut = (info: CopilotInfo): CopilotInfo => ({
		...info,
		enabled: info.aiModels.length > 0 && !disabled && !info.workspaceDisabled
	})
	copilotInfo.update(withOptOut)
	for (const [workspace, info] of workspaceCopilotInfos) {
		workspaceCopilotInfos.set(workspace, withOptOut(info))
	}
})

/** Strip the deprecated /thinking suffix from a configured model slot, if present. */
function stripModelSuffix(model: AIProviderModel | undefined): AIProviderModel | undefined {
	return model ? { ...model, model: stripLegacyThinkingSuffix(model.model) } : model
}

/** Dedupe model entries by provider+model (legacy /thinking entries collapse onto the plain model). */
function dedupeModels(models: AIProviderModel[]): AIProviderModel[] {
	const seen = new Set<string>()
	return models.filter((m) => {
		const key = `${m.provider}:${m.model}`
		if (seen.has(key)) {
			return false
		}
		seen.add(key)
		return true
	})
}

// The workspace copilotInfo currently reflects: the page's, which an AI session's may not be.
// Session code must not point them at its own workspace.
export const copilotWorkspace = writable<string | undefined>(undefined)

function buildCopilotInfo(aiConfig: AIConfig, userDisabled: boolean): CopilotInfo {
	if (Object.keys(aiConfig.providers ?? {}).length > 0) {
		const aiModels = dedupeModels(
			Object.entries(aiConfig.providers ?? {}).flatMap(([provider, providerConfig]) =>
				providerConfig.models.map((m) => ({
					// Strip the deprecated /thinking suffix from workspace-configured models.
					model: stripLegacyThinkingSuffix(m),
					provider: provider as AIProvider
				}))
			)
		)
		const webSearchEnabledProviders = Object.fromEntries(
			Object.entries(aiConfig.providers ?? {}).map(([provider, providerConfig]) => [
				provider,
				providerConfig.web_search_enabled !== false
			])
		) as Partial<Record<AIProvider, boolean>>

		const workspaceDisabled = aiConfig.copilot_disabled === true
		return {
			// Providers are configured; only the workspace or per-user opt-outs can gate it off.
			enabled: !workspaceDisabled && !userDisabled,
			workspaceDisabled,
			// Strip the deprecated /thinking suffix from the configured model slots too,
			// otherwise a workspace whose default still carries it sends an invalid model id.
			codeCompletionModel: stripModelSuffix(aiConfig.code_completion_model),
			defaultModel: stripModelSuffix(aiConfig.default_model),
			metadataModel: stripModelSuffix(aiConfig.metadata_model),
			aiModels: aiModels,
			customPrompts: aiConfig.custom_prompts ?? {},
			maxTokensPerModel: aiConfig.max_tokens_per_model ?? {},
			contextWindowPerModel: aiConfig.context_window_per_model ?? {},
			webSearchEnabledProviders,
			webSearchBackend: aiConfig.web_search?.provider,
			modelPricing: aiConfig.model_pricing ?? {},
			freeTier: aiConfig.free_tier,
			workspaceModelsDisabled: aiConfig.workspace_models_in_flows_disabled === true,
			customAiReasoningLevels: aiConfig.custom_ai_reasoning_levels
		}
	} else {
		return {
			enabled: false,
			workspaceDisabled: aiConfig.copilot_disabled === true,
			codeCompletionModel: undefined,
			defaultModel: undefined,
			metadataModel: undefined,
			aiModels: [],
			customPrompts: {},
			maxTokensPerModel: {},
			contextWindowPerModel: {},
			webSearchEnabledProviders: {},
			modelPricing: {},
			// An exhausted free grant lands here — no providers, but the reason AI is off
			// is "you used it up", not "you never set it up".
			freeTier: aiConfig.free_tier,
			workspaceModelsDisabled: aiConfig.workspace_models_in_flows_disabled === true
		}
	}
}

export function isWebSearchEnabledForProvider(
	provider: AIProvider | undefined,
	info: CopilotInfo = get(copilotInfo)
): boolean {
	if (!provider) {
		return false
	}
	return info.webSearchEnabledProviders?.[provider] ?? true
}

export function getCurrentModel(): ReasoningProviderModel {
	return resolveModelFor(get(copilotInfo), get(copilotSessionModel))
}

export function resolveModelFor(
	info: CopilotInfo,
	pick: ReasoningProviderModel | undefined
): ReasoningProviderModel {
	const model = tryResolveModelFor(info, pick)
	if (!model) {
		throw new Error('No model selected')
	}
	return model
}

export function getMetadataModel(): AIProviderModel {
	return resolveMetadataModelFor(get(copilotInfo))
}

export function resolveMetadataModelFor(info: CopilotInfo): AIProviderModel {
	const model = info.metadataModel ?? info.defaultModel ?? info.aiModels[0]
	if (!model) {
		throw new Error('No model selected')
	}
	return model
}

export function tryGetCurrentModel(): ReasoningProviderModel | undefined {
	return tryResolveModelFor(get(copilotInfo), get(copilotSessionModel))
}

/** `workspace`'s AI config if loaded; otherwise starts loading it and returns undefined. */
export function getWorkspaceCopilotInfo(workspace: string): CopilotInfo | undefined {
	const info = workspaceCopilotInfos.get(workspace)
	if (!info) {
		loadWorkspaceCopilotInfo(workspace).catch((e) =>
			console.error(`Failed to load the AI config of workspace ${workspace}`, e)
		)
	}
	return info
}

export function workspaceCopilotInfoFailed(workspace: string): boolean {
	return failedWorkspaceCopilotInfos.has(workspace)
}

// The tab's copy follows only when it describes this workspace: a session's may be another.
function keepWorkspaceCopilotInfo(workspace: string, info: CopilotInfo) {
	workspaceCopilotInfos.set(workspace, info)
	failedWorkspaceCopilotInfos.delete(workspace)
	if (get(copilotWorkspace) === workspace) copilotInfo.set(info)
}

/** `workspace`'s AI config for a request made on its behalf, whatever workspace the tab's is.
 * Fetched once and kept until invalidated. `fresh` refetches a config that may have changed
 * elsewhere: unlike after a save, the one held stays readable until the new one lands, so what
 * shows it does not blank meanwhile, and a load already in flight is as fresh and is shared. */
export function loadWorkspaceCopilotInfo(workspace: string, fresh = false): Promise<CopilotInfo> {
	// Untracked: an effect that refreshes would otherwise rerun on its own refresh, forever.
	const known = untrack(() => workspaceCopilotInfos.get(workspace))
	if (known && !fresh) return Promise.resolve(known)
	let load = workspaceLoads.get(workspace)
	if (!load) {
		const version = versionOf(workspace)
		load = WorkspaceService.getCopilotInfo({ workspace })
			// Settled before the retry below, which would otherwise be handed this same load.
			.finally(() => workspaceLoads.delete(workspace))
			.then((config) => {
				if (version !== versionOf(workspace)) return loadWorkspaceCopilotInfo(workspace)
				const info = buildCopilotInfo(config, get(aiUserDisabled))
				keepWorkspaceCopilotInfo(workspace, info)
				return info
			})
			.catch((e) => {
				failedWorkspaceCopilotInfos.add(workspace)
				throw e
			})
		workspaceLoads.set(workspace, load)
	}
	return load
}

/** After a save of `workspace`'s AI config, with the effective config the save returned: what
 * shows it keeps a config throughout, where invalidating would blank it until the refetch. A load
 * started before the save still refetches. */
export function applySavedWorkspaceCopilotInfo(workspace: string, aiConfig: AIConfig) {
	const info = buildCopilotInfo(aiConfig, get(aiUserDisabled))
	workspaceVersions.set(workspace, (workspaceVersions.get(workspace) ?? 0) + 1)
	keepWorkspaceCopilotInfo(workspace, info)
}

/** After a save of `workspace`'s AI config, or with none of a config every workspace inherits
 * (the instance's): the next request refetches. */
export function invalidateWorkspaceCopilotInfo(workspace?: string) {
	if (workspace) {
		workspaceVersions.set(workspace, (workspaceVersions.get(workspace) ?? 0) + 1)
		workspaceCopilotInfos.delete(workspace)
	} else {
		allWorkspacesVersion++
		workspaceCopilotInfos.clear()
	}
}

/** Sets the last pick, which everything without a pick of its own follows, a session included
 * until it has one. */
export function setLastModelPick(model: ReasoningProviderModel) {
	copilotSessionModel.set(model)
	storePick(LAST_PICK_SETTINGS, model)
}

export function setScriptGenModelPick(model: ReasoningProviderModel) {
	scriptGenModel.set(model)
	storePick(SCRIPT_GEN_PICK_SETTINGS, model)
}

export function setAiReviewModelPick(model: ReasoningProviderModel) {
	aiReviewModel.set(model)
	storePick(AI_REVIEW_PICK_SETTINGS, model)
}

// Leaves copilotSessionModel alone: the pick is shared with sessions in other workspaces, which may
// offer a model this one does not.
export function setCopilotInfo(aiConfig: AIConfig) {
	copilotInfo.set(buildCopilotInfo(aiConfig, get(aiUserDisabled)))
}

function isOffered(info: CopilotInfo, model: AIProviderModel): boolean {
	return info.aiModels.some((m) => m.model === model.model && m.provider === model.provider)
}

/** The model a request for `info`'s workspace sends: `pick` when that workspace offers it, else
 * its default, else its first model. Never a pick the workspace does not offer. `pick` is required
 * so that a session passes its own rather than silently following the shared one. */
export function tryResolveModelFor(
	info: CopilotInfo,
	pick: ReasoningProviderModel | undefined
): ReasoningProviderModel | undefined {
	if (pick && isOffered(info, pick)) return pick
	return info.defaultModel ?? info.aiModels[0]
}

/** A workspace a request is made for and that workspace's AI config, kept together so a request
 * never pairs one workspace's credentials with another's settings. */
export type AiTarget = { workspace: string; info: CopilotInfo }

/** What an AI session sends with, for code that otherwise reads the tab's model and config.
 * Both are undefined while the session's config is loading. */
export type SessionAi = { model: ReasoningProviderModel | undefined; info: CopilotInfo | undefined }

/** This user's key: the prompts go into every chat's system prompt, so a shared browser must not
 * hand one account's to the next. Undefined until the user is known; nothing is read or written
 * then. The first user to load claims what the unscoped key held. */
function userCustomPromptsKey(): string | undefined {
	const key = scopedKey(USER_CUSTOM_PROMPTS_KEY)
	migrateLegacyLocalStorage(USER_CUSTOM_PROMPTS_KEY, key)
	return key
}

const AI_FIX_REQUEST_KEY = 'userAiFixRequest'
export const DEFAULT_AI_FIX_REQUEST = 'Find out why it failed, then fix the code.'

/** What the AI Fix button asks for after describing the failing run. The button sends it as
 * the user's own message, so it outranks a system prompt that says to leave the code alone:
 * a user who wants a diagnosis only has to change this, not argue with it. Empty = default. */
export const userAiFixRequest = writable<string>(getLocalSetting(AI_FIX_REQUEST_KEY) ?? '')

export function setUserAiFixRequest(value: string) {
	const trimmed = value.trim()
	userAiFixRequest.set(trimmed)
	storeLocalSetting(AI_FIX_REQUEST_KEY, trimmed || undefined)
}

export function getUserCustomPrompts(): Record<string, string> {
	const key = userCustomPromptsKey()
	const stored = key ? getLocalSetting(key) : undefined
	if (stored) {
		try {
			return JSON.parse(stored)
		} catch (e) {
			console.error('Failed to parse user custom prompts', e)
			return {}
		}
	}
	return {}
}

/** False when no user is known yet, and nothing was saved. */
export function setUserCustomPrompts(prompts: Record<string, string>): boolean {
	const key = userCustomPromptsKey()
	if (!key) return false
	storeLocalSetting(key, JSON.stringify(prompts))
	return true
}

/** The editor modes' custom instructions, each slice labelled with who set it: a workspace
 * admin's are not the user's words, and the model must not take them as such. */
export function getCombinedCustomPrompt(mode: string): string | undefined {
	const { workspace, user } = getCustomPromptParts(mode)
	const blocks = [
		workspace &&
			`WORKSPACE INSTRUCTIONS (configured by a workspace admin, shared by everyone in this workspace):\n${workspace}`,
		user && `USER INSTRUCTIONS (this user's personal instructions):\n${user}`
	].filter((b): b is string => !!b)
	return blocks.length > 0 ? blocks.join('\n\n') : undefined
}

// Like getCombinedCustomPrompt but keeps the workspace and user slices separate so the
// Global system prompt can label them distinctly — only the user slice is editable by the
// update_user_instructions tool.
export function getCustomPromptParts(
	mode: string,
	customPrompts: Record<string, string> | undefined = get(copilotInfo).customPrompts
): { workspace?: string; user?: string } {
	const workspace = customPrompts?.[mode]?.trim() || undefined
	const user = getUserCustomPrompts()[mode]?.trim() || undefined
	return { workspace, user }
}
