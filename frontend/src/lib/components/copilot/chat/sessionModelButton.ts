import type { AIProvider } from '$lib/gen'
import type { CopilotInfo } from '$lib/aiStore'
import type { ChatModelSettingsConfig, ChatModelSettingsReasoning } from '../chatModelSettings'
import { REASONING_OFF, type ReasoningProviderModel } from '../reasoningRegistry'

/** What a session's model button shows, menu aside. */
export function sessionModelButton(
	model: ReasoningProviderModel,
	info: CopilotInfo | undefined,
	onReasoning: (value: string) => void
): Pick<ChatModelSettingsConfig, 'label' | 'shortLabel' | 'title' | 'badge'> & {
	reasoning: ChatModelSettingsReasoning
} {
	// Free tier: the workspace has no key of its own and is spending Windmill's one-time
	// grant. Label it so the user knows whose budget this is, and warn before it runs out
	// rather than letting the grant die mid-task.
	const freeTier = info?.freeTier
	const freeUsedPct = Math.min(100, Math.round((freeTier?.used_ratio ?? 0) * 100))
	return {
		label: model.model,
		// "claude-sonnet-4-6" → "sonnet": the family is what tells Claude models apart at a
		// glance. Other providers' names have no such word, so they stay whole.
		shortLabel: /^claude-([a-z]+)-/.exec(model.model)?.[1],
		title: 'Model & reasoning settings',
		badge: freeTier && !freeTier.exhausted ? { text: 'Free', warn: freeUsedPct >= 80 } : undefined,
		reasoning: {
			provider: model.provider as AIProvider,
			model: model.model,
			value: model.reasoning,
			offToken: REASONING_OFF,
			// The copilot fills an unset effort in before it calls the provider, so unset
			// really does run at the default level and the button may name it. Not for Custom
			// AI, which it sends nothing for (`supportsReasoning`).
			sendsDefaultWhenUnset: model.provider !== 'customai',
			// The session chat's model is always its own to change.
			writable: true,
			typedWhenUnknown: false,
			customAi: info?.customAiReasoningLevels,
			onSelect: onReasoning
		}
	}
}
