<script lang="ts">
	/**
	 * The session chat's model button: a fixed ChatModelSettings config over the copilot's
	 * own state — the workspace's configured models, the session's model/effort selection,
	 * and the free-tier grant.
	 */
	import ChatModelSettings from '../ChatModelSettings.svelte'
	import { carriedReasoning, type ChatModelSettingsConfig } from '../chatModelSettings'
	import type { AIProvider, AIProviderModel } from '$lib/gen'
	import { getAiChatManager } from './aiChatManagerContext'
	import { getChatViewHost } from './chatViewHost'
	import { thinkingPreferences } from './thinkingPreferences.svelte'
	import {
		getReasoningCapability,
		REASONING_OFF,
		type ReasoningProviderModel
	} from '../reasoningRegistry'

	const aiChatManager = getAiChatManager()
	const chatHost = getChatViewHost()

	// The model the next turn sends, so the label never names one the workspace does not offer.
	let providerModel = $derived(
		(chatHost.currentModel ?? {
			model: 'No model',
			provider: 'No provider'
		}) as ReasoningProviderModel
	)
	let models = $derived(chatHost.aiInfo?.aiModels ?? [])

	// Free tier: the workspace has no key of its own and is spending Windmill's one-time
	// grant. Label it so the user knows whose budget this is, and warn before it runs out
	// rather than letting the grant die mid-task.
	let freeTier = $derived(chatHost.aiInfo?.freeTier)
	let freeUsedPct = $derived(Math.min(100, Math.round((freeTier?.used_ratio ?? 0) * 100)))
	let freeRunningLow = $derived(!!freeTier && !freeTier.exhausted && freeUsedPct >= 80)

	function selectModel(m: AIProviderModel) {
		const keep = carriedReasoning(
			providerModel.reasoning,
			REASONING_OFF,
			getReasoningCapability(m.provider, m.model, chatHost.aiInfo?.customAiReasoningLevels)
		)
		aiChatManager.pickModel({ ...m, ...(keep !== undefined ? { reasoning: keep } : {}) })
	}

	function selectReasoning(value: string) {
		// With the model, so the reasoning choice persists with it.
		aiChatManager.pickModel({
			...providerModel,
			provider: providerModel.provider as AIProvider,
			reasoning: value
		})
	}

	const config = $derived<ChatModelSettingsConfig>({
		label: providerModel.model,
		// "claude-sonnet-4-6" → "sonnet": the family is what tells Claude models apart at a
		// glance. Other providers' names have no such word, so they stay whole.
		shortLabel: /^claude-([a-z]+)-/.exec(providerModel.model)?.[1],
		title: 'Model & reasoning settings',
		badge: freeTier && !freeTier.exhausted ? { text: 'Free', warn: freeRunningLow } : undefined,
		sections: [
			{
				label: 'Model',
				options: models.map((m) => ({
					key: `${m.provider}/${m.model}`,
					label: m.model,
					selected: m.model === providerModel.model && m.provider === providerModel.provider,
					onSelect: () => selectModel(m)
				}))
			}
		],
		reasoning: {
			provider: providerModel.provider as AIProvider,
			model: providerModel.model,
			value: providerModel.reasoning,
			offToken: REASONING_OFF,
			// The copilot fills an unset effort in before it calls the provider, so unset
			// really does run at the default level and the button may name it. Not for Custom
			// AI, which it sends nothing for (`supportsReasoning`).
			sendsDefaultWhenUnset: providerModel.provider !== 'customai',
			// The session chat's model is always its own to change.
			writable: true,
			typedWhenUnknown: false,
			customAi: chatHost.aiInfo?.customAiReasoningLevels,
			onSelect: selectReasoning
		},
		// A reading preference rather than a model parameter: it applies to every chat in
		// this browser, including thinking already in the transcript. No close(): flipping
		// it should not dismiss the menu.
		bottomItems: () => [
			{
				displayName: 'Always expand thinking',
				selected: thinkingPreferences.expandByDefault,
				action: () => (thinkingPreferences.expandByDefault = !thinkingPreferences.expandByDefault)
			}
		]
	})
</script>

<ChatModelSettings {config} />
