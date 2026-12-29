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
	import { sessionModelButton } from './sessionModelButton'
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
		...sessionModelButton(providerModel, chatHost.aiInfo, selectReasoning),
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
