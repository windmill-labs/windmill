import type { AIProviderModel, ProviderConfig } from '$lib/gen'
import type { CopilotInfo } from '$lib/aiStore'
import { loadStoredConfig } from '../aiProviderStorage'
import { DECISION_AI_PROVIDERS } from './aiProviders'

/** The `resource` of a provider that runs on the workspace AI settings through the AI proxy. */
export const WORKSPACE_MODELS_RESOURCE = '$ai_settings'

export function isWorkspaceModels(resource: unknown): boolean {
	return resource === WORKSPACE_MODELS_RESOURCE
}

/** Kinds the workspace models path refuses: their requests need the provider's own client. */
export const RESOURCE_ONLY_KINDS: readonly string[] = ['googleai', 'aws_bedrock']

export type WorkspaceModel = AIProviderModel & {
	/** Why the model can't be picked here, shown beside it. */
	unavailable?: string
}

/** The workspace's models as an AI agent (or, with `decision`, an AI decision) can use them.
 *  Gemini and Bedrock are refused on this path. A decision runs on OpenAI's decision model only.
 *  The free tier never serves this path, nor a workspace that turned it off, so those have none. */
export function workspaceModels(info: CopilotInfo | undefined, decision = false): WorkspaceModel[] {
	if (!info || info.freeTier || info.workspaceModelsDisabled) return []
	return info.aiModels
		.filter(
			(m) =>
				!decision ||
				(m.provider === 'openai' && DECISION_AI_PROVIDERS.openai.defaultModels.includes(m.model))
		)
		.map((m) => ({
			...m,
			unavailable: RESOURCE_ONLY_KINDS.includes(m.provider) ? 'Needs an AI resource' : undefined
		}))
}

/** The workspace model a step starts on: the default model when an agent can use it, else the
 *  first one that can be used. */
export function defaultWorkspaceModel(
	info: CopilotInfo | undefined,
	decision = false
): AIProviderModel | undefined {
	const usable = workspaceModels(info, decision).filter((m) => !m.unavailable)
	const preferred = info?.defaultModel
	return (
		usable.find((m) => m.provider === preferred?.provider && m.model === preferred?.model) ??
		usable[0]
	)
}

/** The provider a new AI agent starts on: the personal default, unless it names a workspace model
 *  the workspace no longer offers; else the workspace's default model; else nothing picked.
 *  `info` undefined means the AI settings could not be read, which says nothing against the
 *  personal default: the picker flags it later if the workspace really dropped the model. */
export function newAgentProvider(info: CopilotInfo | undefined): ProviderConfig {
	const stored = loadStoredConfig()
	if (
		stored &&
		(!info ||
			!isWorkspaceModels(stored.resource) ||
			workspaceModels(info).some(
				(m) => !m.unavailable && m.provider === stored.kind && m.model === stored.model
			))
	) {
		return stored
	}
	const model = defaultWorkspaceModel(info)
	if (model) {
		return { kind: model.provider, model: model.model, resource: WORKSPACE_MODELS_RESOURCE }
	}
	return { kind: 'openai', resource: '', model: '' }
}
