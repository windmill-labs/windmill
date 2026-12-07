<script lang="ts">
	import {
		ResourceService,
		WorkspaceService,
		type AIConfig,
		type AIProvider,
		type AIWebSearchConfig,
		type GetCopilotSettingsStateResponse,
		type InstanceAISummary,
		type ModelPriceOverride
	} from '$lib/gen'
	import { workspaceStore } from '$lib/stores'
	import { copilotInfo } from '$lib/aiStore'
	import { sendUserToast } from '$lib/toast'
	import {
		AI_PROVIDERS,
		fetchAvailableModels,
		getModelMaxTokens,
		providerSupportsWebSearch
	} from '../copilot/lib'
	import {
		getKnownModelContextWindow,
		getModelContextWindowFromTable
	} from '../copilot/modelConfig'
	import { resolveRequestReasoning } from '../copilot/reasoningRegistry'
	import { supportsAutocomplete } from '../copilot/utils'
	import TestAiKey from '../copilot/TestAIKey.svelte'
	import Label from '../Label.svelte'
	import SettingsPageHeader from '../settings/SettingsPageHeader.svelte'
	import ResourcePicker from '../ResourcePicker.svelte'
	import Toggle from '../Toggle.svelte'
	import Select from '../select/Select.svelte'
	import Button from '../common/button/Button.svelte'
	import MultiSelect from '../select/MultiSelect.svelte'
	import { safeSelectItems } from '../select/utils.svelte'
	import Badge from '../common/badge/Badge.svelte'
	import Tooltip from '../Tooltip.svelte'
	import ModelTokenLimits from './ModelTokenLimits.svelte'
	import ModelPricing from './ModelPricing.svelte'
	import AiUsagePanel from './AiUsagePanel.svelte'
	import { invalidateWorkspaceCopilotInfo, setCopilotInfo } from '$lib/aiStore'
	import { backupSettingsChanged } from '$lib/components/sessions/sessionMirror.svelte'
	import TextInput from '../text_input/TextInput.svelte'
	import AIPromptsModal from '../settings/AIPromptsModal.svelte'
	import { Settings } from 'lucide-svelte'
	import { untrack } from 'svelte'
	import { slide } from 'svelte/transition'
	import SettingsFooter from './SettingsFooter.svelte'
	import InstanceFallbackSettings from './InstanceFallbackSettings.svelte'
	import SettingCard from '../instanceSettings/SettingCard.svelte'

	let {
		initialConfig = undefined,
		hasUnsavedChanges = $bindable(false),
		workspace = undefined,
		hasInstanceAiConfig = false,
		usesInstanceAiConfig = false,
		instanceAiSummary = undefined,
		customSave = undefined,
		onSave = undefined,
		title = 'Windmill AI',
		description = 'Windmill AI integrates with your favorite AI providers and models.',
		link = 'https://www.windmill.dev/docs/core_concepts/ai_generation',
		promptScope = 'workspace'
	}: {
		initialConfig?: AIConfig | undefined
		hasUnsavedChanges?: boolean
		workspace?: string | undefined
		hasInstanceAiConfig?: boolean
		usesInstanceAiConfig?: boolean
		instanceAiSummary?: InstanceAISummary
		customSave?: (config: AIConfig) => Promise<void>
		onSave?: (savedConfig: AIConfig, info?: GetCopilotSettingsStateResponse) => void | Promise<void>
		title?: string
		description?: string
		link?: string
		promptScope?: 'workspace' | 'instance'
	} = $props()

	let effectiveWorkspace = $derived(workspace ?? $workspaceStore!)

	// --- Internal state ---
	let aiProviders: Exclude<AIConfig['providers'], undefined> = $state({})
	let codeCompletionModel: string | undefined = $state(undefined)
	let defaultModel: string | undefined = $state(undefined)
	let metadataModel: string | undefined = $state(undefined)
	let customPrompts: Record<string, string> = $state({})
	let maxTokensPerModel: Record<string, number> = $state({})
	let contextWindowPerModel: Record<string, number> = $state({})
	let modelPricing: Record<string, ModelPriceOverride> = $state({})
	let usingOpenaiClientCredentialsOauth = $state(false)
	let workspaceOverrideEditorOpened = $state(false)
	let copilotDisabled = $state(false)
	let workspaceModelsDisabled = $state(false)
	let sessionsStorageDisabled = $state(false)
	let sessionsRetentionDays: number | undefined = $state(undefined)
	let webSearch: AIWebSearchConfig | undefined = $state(undefined)

	// --- Initial state for dirty tracking ---
	let initialAiProviders: Exclude<AIConfig['providers'], undefined> = $state({})
	let initialCodeCompletionModel: string | undefined = $state(undefined)
	let initialDefaultModel: string | undefined = $state(undefined)
	let initialMetadataModel: string | undefined = $state(undefined)
	let initialCustomPrompts: Record<string, string> = $state({})
	let initialMaxTokensPerModel: Record<string, number> = $state({})
	let initialContextWindowPerModel: Record<string, number> = $state({})
	let initialModelPricing: Record<string, ModelPriceOverride> = $state({})
	let initialPrompts: Record<string, string> = $state({})
	let initialCopilotDisabled = $state(false)
	let initialWorkspaceModelsDisabled = $state(false)
	let initialSessionsStorageDisabled = $state(false)
	let initialSessionsRetentionDays: number | undefined = $state(undefined)
	let initialWebSearch: AIWebSearchConfig | undefined = $state(undefined)
	let lastLoadedConfigKey = $state<string | undefined>(undefined)

	function clone<T>(v: T): T {
		return JSON.parse(JSON.stringify(v))
	}

	function normalizeProviderSettings(
		providers: Exclude<AIConfig['providers'], undefined>
	): Exclude<AIConfig['providers'], undefined> {
		return Object.fromEntries(
			Object.entries(providers).map(([provider, config]) => [
				provider,
				providerSupportsWebSearch(provider as AIProvider)
					? { ...config, web_search_enabled: config.web_search_enabled ?? true }
					: config
			])
		)
	}

	function applyConfig(config: AIConfig | undefined) {
		aiProviders = normalizeProviderSettings(clone(config?.providers ?? {}))
		defaultModel = config?.default_model?.model
		metadataModel = config?.metadata_model?.model
		codeCompletionModel = config?.code_completion_model?.model
		customPrompts = clone(config?.custom_prompts ?? {})
		maxTokensPerModel = clone(config?.max_tokens_per_model ?? {})
		contextWindowPerModel = clone(config?.context_window_per_model ?? {})
		modelPricing = clone(config?.model_pricing ?? {})
		copilotDisabled = config?.copilot_disabled === true
		workspaceModelsDisabled = config?.workspace_models_in_flows_disabled === true
		sessionsStorageDisabled = config?.sessions_storage_disabled === true
		sessionsRetentionDays = config?.sessions_retention_days
		webSearch = config?.web_search ? clone(config.web_search) : undefined
		for (const mode of ['edit', 'fix', 'gen']) {
			if (!(mode in customPrompts)) {
				customPrompts[mode] = ''
			}
		}
	}

	function storeInitialState() {
		initialAiProviders = clone(aiProviders)
		initialDefaultModel = defaultModel
		initialMetadataModel = metadataModel
		initialCodeCompletionModel = codeCompletionModel
		initialCustomPrompts = clone(customPrompts)
		initialMaxTokensPerModel = clone(maxTokensPerModel)
		initialContextWindowPerModel = clone(contextWindowPerModel)
		initialModelPricing = clone(modelPricing)
		initialPrompts = clone(customPrompts)
		initialCopilotDisabled = copilotDisabled
		initialWorkspaceModelsDisabled = workspaceModelsDisabled
		initialSessionsStorageDisabled = sessionsStorageDisabled
		initialSessionsRetentionDays = sessionsRetentionDays
		initialWebSearch = webSearch ? clone(webSearch) : undefined
	}

	export function loadFromConfig(config: AIConfig | undefined) {
		applyConfig(config)
		storeInitialState()
	}

	export function discard() {
		aiProviders = clone(initialAiProviders)
		defaultModel = initialDefaultModel
		metadataModel = initialMetadataModel
		codeCompletionModel = initialCodeCompletionModel
		customPrompts = clone(initialCustomPrompts)
		maxTokensPerModel = clone(initialMaxTokensPerModel)
		contextWindowPerModel = clone(initialContextWindowPerModel)
		modelPricing = clone(initialModelPricing)
		copilotDisabled = initialCopilotDisabled
		workspaceModelsDisabled = initialWorkspaceModelsDisabled
		sessionsStorageDisabled = initialSessionsStorageDisabled
		sessionsRetentionDays = initialSessionsRetentionDays
		webSearch = initialWebSearch ? clone(initialWebSearch) : undefined
	}

	$effect(() => {
		const configKey = JSON.stringify(initialConfig ?? {})
		if (configKey === lastLoadedConfigKey) {
			return
		}
		lastLoadedConfigKey = configKey
		untrack(() => {
			loadFromConfig(initialConfig)
		})
	})

	// Check if openai_client_credentials_oauth resource type exists
	async function loadOpenaiOauthFlag() {
		try {
			usingOpenaiClientCredentialsOauth = await ResourceService.existsResourceType({
				workspace: effectiveWorkspace,
				path: 'openai_client_credentials_oauth'
			})
		} catch {
			usingOpenaiClientCredentialsOauth = false
		}
	}
	loadOpenaiOauthFlag()

	// --- Dirty tracking ---
	let dirty = $derived(
		JSON.stringify(aiProviders) !== JSON.stringify(initialAiProviders) ||
			defaultModel !== initialDefaultModel ||
			metadataModel !== initialMetadataModel ||
			codeCompletionModel !== initialCodeCompletionModel ||
			JSON.stringify(customPrompts) !== JSON.stringify(initialCustomPrompts) ||
			JSON.stringify(maxTokensPerModel) !== JSON.stringify(initialMaxTokensPerModel) ||
			JSON.stringify(contextWindowPerModel) !== JSON.stringify(initialContextWindowPerModel) ||
			JSON.stringify(modelPricing) !== JSON.stringify(initialModelPricing) ||
			copilotDisabled !== initialCopilotDisabled ||
			workspaceModelsDisabled !== initialWorkspaceModelsDisabled ||
			sessionsStorageDisabled !== initialSessionsStorageDisabled ||
			sessionsRetentionDays !== initialSessionsRetentionDays ||
			JSON.stringify(webSearch) !== JSON.stringify(initialWebSearch)
	)

	$effect(() => {
		hasUnsavedChanges = dirty
	})

	// --- Model fetching ---
	let fetchedAiModels = $state(false)
	let availableAiModels = $state(
		Object.fromEntries(
			Object.keys(AI_PROVIDERS).map((provider) => [provider, AI_PROVIDERS[provider].defaultModels])
		) as Record<AIProvider, string[]>
	)

	let modalOpen = $state(false)
	let hasPromptsChanges = $derived(
		Array.from(new Set([...Object.keys(customPrompts), ...Object.keys(initialPrompts)])).some(
			(key) => {
				const currentValue = customPrompts[key] || ''
				const initialValue = initialPrompts[key] || ''
				return currentValue !== initialValue
			}
		)
	)
	let promptCount = $derived(
		Object.values(customPrompts).filter((p) => p?.trim().length > 0).length
	)
	// The instance's switch reaches only a workspace that runs on the instance's providers.
	let instanceWorkspaceModelsOff = $derived(
		usesInstanceAiConfig &&
			Object.keys(aiProviders).length === 0 &&
			instanceAiSummary?.workspace_models_in_flows_disabled === true
	)
	let showWorkspaceOverrideEditor = $derived(
		!usesInstanceAiConfig || Object.keys(aiProviders).length > 0 || workspaceOverrideEditorOpened
	)

	let selectedAiModels = $derived(Object.values(aiProviders).flatMap((p) => p.models))
	let modelProviderMap = $derived(
		Object.fromEntries(
			Object.entries(aiProviders).flatMap(([provider, config]) =>
				config.models.map((m) => [m, provider as AIProvider])
			)
		)
	)
	// Keep model selections valid: when a selected model is no longer in the
	// configured providers (provider disabled or model removed from the list),
	// clear it. The default chat model then falls back to the first configured
	// model rather than pointing at a model that no longer exists.
	$effect(() => {
		if (defaultModel && !selectedAiModels.includes(defaultModel)) {
			defaultModel = undefined
		}
		if (metadataModel && !selectedAiModels.includes(metadataModel)) {
			metadataModel = undefined
		}
		if (codeCompletionModel && !selectedAiModels.includes(codeCompletionModel)) {
			codeCompletionModel = undefined
		}
	})

	$effect(() => {
		;(async () => {
			if (fetchedAiModels) {
				return
			}
			for (const provider of Object.keys(aiProviders)) {
				try {
					const models = await fetchAvailableModels(
						aiProviders[provider].resource_path,
						effectiveWorkspace,
						provider as AIProvider
					)
					availableAiModels[provider] = models
				} catch (e) {
					console.error('failed to fetch models for provider', provider, e)
					availableAiModels[provider] = AI_PROVIDERS[provider].defaultModels
				}
			}
			fetchedAiModels = true
		})()
	})

	function resetPrompts() {
		customPrompts = { ...initialPrompts }
		sendUserToast('Reset to last saved state')
	}

	function buildConfig(): AIConfig {
		const code_completion_model =
			codeCompletionModel && modelProviderMap[codeCompletionModel]
				? { model: codeCompletionModel, provider: modelProviderMap[codeCompletionModel] }
				: undefined
		const default_model =
			defaultModel && modelProviderMap[defaultModel]
				? { model: defaultModel, provider: modelProviderMap[defaultModel] }
				: undefined
		const metadata_model =
			metadataModel && modelProviderMap[metadataModel]
				? { model: metadataModel, provider: modelProviderMap[metadataModel] }
				: undefined
		const custom_prompts: Record<string, string> = Object.entries(customPrompts)
			.filter(([_, prompt]) => prompt.trim().length > 0)
			.reduce((acc, [mode, prompt]) => ({ ...acc, [mode]: prompt }), {})

		// The flags, the retention, the search API and the prompts are what a workspace on
		// instance defaults still stores of its own.
		const flags = {
			copilot_disabled: copilotDisabled ? true : undefined,
			workspace_models_in_flows_disabled: workspaceModelsDisabled ? true : undefined,
			sessions_storage_disabled: sessionsStorageDisabled ? true : undefined,
			sessions_retention_days: sessionsRetentionDays,
			web_search: webSearch
		}
		return Object.keys(aiProviders ?? {}).length > 0
			? {
					providers: aiProviders,
					code_completion_model,
					default_model,
					metadata_model,
					custom_prompts: Object.keys(custom_prompts).length > 0 ? custom_prompts : undefined,
					max_tokens_per_model:
						Object.keys(maxTokensPerModel).length > 0 ? maxTokensPerModel : undefined,
					context_window_per_model:
						Object.keys(contextWindowPerModel).length > 0 ? contextWindowPerModel : undefined,
					model_pricing: Object.keys(modelPricing).length > 0 ? modelPricing : undefined,
					...flags
				}
			: {
					custom_prompts: Object.keys(custom_prompts).length > 0 ? custom_prompts : undefined,
					...flags
				}
	}

	// The server refuses anything outside this range; the input holds the same bounds.
	const MAX_SESSIONS_RETENTION_DAYS = 3650
	let retentionInvalid = $derived(
		sessionsRetentionDays !== undefined &&
			(!Number.isInteger(sessionsRetentionDays) ||
				sessionsRetentionDays < 1 ||
				sessionsRetentionDays > MAX_SESSIONS_RETENTION_DAYS)
	)

	const WEB_SEARCH_PROVIDERS: { label: string; value: AIWebSearchConfig['provider'] }[] = [
		{ label: 'Exa', value: 'exa' },
		{ label: 'Tavily', value: 'tavily' },
		{ label: 'Linkup', value: 'linkup' },
		{ label: 'DeepSeek', value: 'deepseek' }
	]

	function isSaveDisabled(): boolean {
		return (
			!Object.values(aiProviders).every((p) => p.resource_path) ||
			(metadataModel != undefined && metadataModel.length === 0) ||
			(codeCompletionModel != undefined && codeCompletionModel.length === 0) ||
			(webSearch != undefined && !webSearch.resource_path) ||
			retentionInvalid
		)
	}

	export async function saveIfDirtyAndValid(): Promise<boolean> {
		if (!dirty) {
			return true
		}

		if (isSaveDisabled()) {
			sendUserToast('Complete AI settings before leaving this page', true)
			return false
		}

		await editCopilotConfig()
		return true
	}

	async function editCopilotConfig(): Promise<void> {
		const config = buildConfig()
		const backupsToggled = sessionsStorageDisabled !== initialSessionsStorageDisabled
		let settingsState: GetCopilotSettingsStateResponse | undefined

		if (customSave) {
			await customSave(config)
		} else {
			const response = await WorkspaceService.editCopilotConfig({
				workspace: effectiveWorkspace,
				requestBody: config
			})
			setCopilotInfo(response.effective_ai_config)
			invalidateWorkspaceCopilotInfo(effectiveWorkspace)
			settingsState = {
				has_instance_ai_config: response.has_instance_ai_config,
				uses_instance_ai_config: response.uses_instance_ai_config,
				instance_ai_summary: response.instance_ai_summary
			}
			sendUserToast('AI settings updated')
			// This page's session backups follow the switch at once, rather than at the
			// next page load.
			if (backupsToggled) backupSettingsChanged(effectiveWorkspace)
		}
		storeInitialState()
		// Hand the parent what was persisted: it owns `initialConfig`, and this component is
		// destroyed on a settings tab switch, so a stale prop returns as editor state on remount
		// and is written back by the next save. Clone it, since `providers` aliases our `$state`
		// and the `lastLoadedConfigKey` guard would then track our own edits; pre-arm that guard
		// so the prop update does not re-apply the config over what the editor now shows.
		const savedConfig = clone(config)
		lastLoadedConfigKey = JSON.stringify(savedConfig)
		await onSave?.(savedConfig, settingsState)
	}

	async function onAiProviderChange(provider: AIProvider) {
		if (aiProviders[provider].resource_path) {
			try {
				const models = await fetchAvailableModels(
					aiProviders[provider].resource_path,
					effectiveWorkspace,
					provider as AIProvider
				)
				availableAiModels[provider] = models
			} catch (e) {
				console.error('failed to fetch models for provider', provider, e)
				availableAiModels[provider] = AI_PROVIDERS[provider].defaultModels
			}
		}

		if (
			aiProviders[provider]?.resource_path &&
			aiProviders[provider]?.models.length === 0 &&
			availableAiModels[provider].length > 0
		) {
			aiProviders[provider].models = availableAiModels[provider].slice(0, 1)
		}
	}

	const autocompleteModels = $derived(selectedAiModels.filter(supportsAutocomplete))
</script>

<SettingsPageHeader {title} {description} {link} />

<div class="flex flex-col gap-6 mt-4 pb-8">
	{#if usesInstanceAiConfig}
		<div
			class="p-3 border border-blue-200 dark:border-blue-700 bg-blue-50 dark:bg-blue-900/20 rounded-md text-xs text-secondary"
		>
			Instance-level AI settings are currently active. Configure workspace-specific settings below
			to override them.
		</div>
		<InstanceFallbackSettings
			{instanceAiSummary}
			{showWorkspaceOverrideEditor}
			onToggleOverride={() => (workspaceOverrideEditorOpened = !workspaceOverrideEditorOpened)}
		/>
	{:else if hasInstanceAiConfig && Object.keys(aiProviders).length > 0}
		<div
			class="p-3 border border-surface-hover bg-surface-secondary rounded-md text-xs text-secondary"
		>
			This workspace uses its own AI providers and models instead of the instance's. Remove them to
			use the instance's again.
		</div>
	{/if}
	{#if showWorkspaceOverrideEditor}
		<SettingCard label="AI Providers">
			<div class="flex flex-col gap-4">
				{#each Object.entries(AI_PROVIDERS) as [provider, details] (provider)}
					<div class="flex flex-col">
						<div class="flex flex-row gap-2">
							<Toggle
								options={{
									right: details.label
								}}
								checked={!!aiProviders[provider]}
								on:change={(e) => {
									if (e.detail) {
										aiProviders = {
											...aiProviders,
											[provider]: {
												resource_path: '',
												models:
													availableAiModels[provider].length > 0
														? [availableAiModels[provider][0]]
														: [],
												...(providerSupportsWebSearch(provider as AIProvider)
													? { web_search_enabled: true }
													: {})
											}
										}
									} else {
										aiProviders = Object.fromEntries(
											Object.entries(aiProviders).filter(([key]) => key !== provider)
										)
										// Stale model selections are cleared reactively (see the validity $effect above).
									}
								}}
							/>
							{#if provider === 'anthropic'}
								<Badge color="blue">
									Recommended
									<Tooltip>
										Anthropic models handle tool calls better than other providers, which makes them
										a better choice for AI chat.
									</Tooltip>
								</Badge>
							{/if}
						</div>

						{#if aiProviders[provider]}
							<div
								class="mb-4 flex flex-col gap-6 border p-4 rounded-md mt-2"
								transition:slide|local={{ duration: 150 }}
							>
								<Label label="Resource">
									<div class="flex flex-row gap-1">
										<ResourcePicker
											selectFirst
											{workspace}
											resourceType={provider === 'openai' && usingOpenaiClientCredentialsOauth
												? 'openai_client_credentials_oauth'
												: provider}
											additionalResourceTypes={provider === 'anthropic'
												? ['anthropic_federated', 'vertex_ai_federated']
												: provider === 'googleai'
													? ['vertex_ai_federated']
													: []}
											initialValue={aiProviders[provider].resource_path}
											bind:value={
												() => aiProviders[provider].resource_path || undefined,
												(v) => {
													aiProviders[provider].resource_path = v ?? ''
													onAiProviderChange(provider as AIProvider)
												}
											}
										/>
										<TestAiKey
											aiProvider={provider as AIProvider}
											workspace={effectiveWorkspace}
											resourcePath={aiProviders[provider].resource_path}
											model={aiProviders[provider].models[0]}
										/>
									</div>
								</Label>

								<Label label="Enabled models">
									<MultiSelect
										items={safeSelectItems([
											...availableAiModels[provider],
											...aiProviders[provider].models
										])}
										bind:value={aiProviders[provider].models}
										placeholder="Select models"
										onCreateItem={(item) =>
											(aiProviders[provider].models = [...aiProviders[provider].models, item])}
									/>
									<p class="text-2xs text-hint">
										If you don't see the model you want, you can type it manually in the selector.
									</p>
								</Label>

								{#if providerSupportsWebSearch(provider as AIProvider)}
									<Label label="Web search">
										<Toggle
											options={{
												right: 'Enable native web search',
												rightTooltip:
													provider === 'deepseek'
														? 'Uses DeepSeek web search automatically in chat with deepseek-v4-pro, the only DeepSeek model that serves it.'
														: 'Uses the provider-native web search tool automatically in chat.'
											}}
											checked={aiProviders[provider].web_search_enabled !== false}
											on:change={(e) => {
												aiProviders[provider].web_search_enabled = e.detail
											}}
										/>
									</Label>
								{/if}
							</div>
						{/if}
					</div>
				{/each}
			</div>
		</SettingCard>

		<SettingCard label="Default chat model">
			{#key Object.keys(aiProviders).length}
				<Select
					items={safeSelectItems(selectedAiModels)}
					bind:value={defaultModel}
					disabled={false}
					placeholder="Select a default model"
					size="sm"
					class="max-w-lg"
					clearable
				/>
			{/key}
		</SettingCard>

		<SettingCard
			label="Metadata generation model"
			description="Used for automatic summaries, descriptions, and tool names."
			tooltip="If unset, the default chat model is used."
		>
			{#key Object.keys(aiProviders).length}
				<Select
					items={safeSelectItems(selectedAiModels)}
					bind:value={metadataModel}
					disabled={false}
					placeholder="Use default chat model"
					size="sm"
					class="max-w-lg"
					clearable
				/>
			{/key}
		</SettingCard>

		<!-- Code completion group for animation purposes -->
		<div>
			<SettingCard label="Code completion">
				<Toggle
					on:change={(e) => {
						if (e.detail) {
							codeCompletionModel = autocompleteModels[0] ?? ''
						} else {
							codeCompletionModel = undefined
						}
					}}
					checked={codeCompletionModel != undefined}
					disabled={autocompleteModels.length == 0}
					options={{
						right: 'Enable code completion',
						rightTooltip:
							'We currently support Mistral Codestral and DeepSeek FIM models for code completion.'
					}}
				/>
			</SettingCard>

			{#if codeCompletionModel != undefined}
				<div transition:slide|local={{ duration: 150 }} class="mt-6">
					<SettingCard label="Code completion model">
						<Select
							items={safeSelectItems(autocompleteModels)}
							bind:value={codeCompletionModel}
							disabled={false}
							placeholder="Select a code completion model"
							size="sm"
						/>
					</SettingCard>
				</div>
			{/if}
		</div>

		<ModelTokenLimits
			{aiProviders}
			bind:limits={maxTokensPerModel}
			label="Model output limits"
			description="The maximum output tokens for each model."
			tooltip="These limits apply to all AI chat interactions in the workspace."
			min={1}
			max={2_000_000}
			getDefault={(provider, model) => ({
				// What a chat sends at the default effort; the budget depends on it.
				tokens: getModelMaxTokens(provider, model, resolveRequestReasoning({ provider, model })),
				assumed: false
			})}
		/>

		<ModelTokenLimits
			{aiProviders}
			bind:limits={contextWindowPerModel}
			label="Model context windows"
			description="The context size AI chat plans for with each model."
			tooltip="Older messages are summarized as a conversation nears it. Set it for models the built-in list does not know, such as local models served through Custom AI."
			min={1024}
			max={10_000_000}
			getDefault={(_, model) => ({
				tokens: getModelContextWindowFromTable(model),
				assumed: getKnownModelContextWindow(model) === undefined
			})}
		/>
	{/if}

	<!-- A workspace's prompts apply on whichever providers serve it, instance defaults included. -->
	{#if showWorkspaceOverrideEditor || promptScope === 'workspace'}
		<SettingCard
			label="Custom system prompts"
			description="Customize AI behavior with your own system prompts."
			tooltip={promptScope === 'instance'
				? 'These apply in every workspace, before its own prompts.'
				: 'These apply to all workspace members, after any instance-level prompts.'}
		>
			<div class="flex items-center gap-2 pt-1">
				<Button
					onclick={() => (modalOpen = true)}
					variant="default"
					unifiedSize="sm"
					startIcon={{ icon: Settings }}
					disabled={promptScope === 'instance' && Object.keys(aiProviders ?? {}).length === 0}
				>
					Configure AI prompts
				</Button>
				{#if promptCount > 0}
					<span class="text-xs text-secondary">({promptCount} configured)</span>
				{/if}
				{#if hasPromptsChanges}
					<Badge color="yellow">Unsaved changes</Badge>
				{/if}
			</div>
		</SettingCard>
	{/if}

	{#if promptScope === 'workspace'}
		<!-- Recorded usage must be priced with the rates the chats actually ran under.
		     A workspace on instance defaults has no rates of its own, so the effective
		     ones come from copilotInfo rather than from this form's (empty) workspace
		     config. -->
		<AiUsagePanel
			workspace={effectiveWorkspace}
			modelPricing={usesInstanceAiConfig ? ($copilotInfo.modelPricing ?? {}) : modelPricing}
		/>
	{/if}

	<!-- Below the usage it explains: the rates are read as a correction to what the
	     table above already shows. Kept on its own `showWorkspaceOverrideEditor` gate so
	     the instance scope, which has no usage panel, still edits rates. -->
	{#if showWorkspaceOverrideEditor}
		<ModelPricing {aiProviders} bind:modelPricing />
	{/if}

	{#if promptScope === 'workspace'}
		<SettingCard
			label="Web search"
			description="The search API AI chat uses when the model has no web search of its own."
			tooltip="Also used when the provider's native web search is turned off above. Members search with the key of the resource picked here, without needing access to it."
		>
			<div class="flex flex-col gap-2 max-w-lg">
				<Select
					items={WEB_SEARCH_PROVIDERS}
					bind:value={
						() => webSearch?.provider,
						(provider) => {
							if (provider === webSearch?.provider) return
							webSearch = provider ? { provider, resource_path: '' } : undefined
						}
					}
					placeholder="No web search API"
					size="sm"
					clearable
				/>
				{#if webSearch}
					{#key webSearch.provider}
						<ResourcePicker
							selectFirst
							{workspace}
							resourceType={webSearch.provider}
							initialValue={webSearch.resource_path}
							bind:value={
								() => webSearch?.resource_path || undefined,
								(v) => {
									if (webSearch) webSearch.resource_path = v ?? ''
								}
							}
						/>
					{/key}
				{/if}
			</div>
		</SettingCard>
	{/if}

	<SettingCard
		label="Workspace models in flows and agents"
		description={promptScope === 'instance'
			? 'Let AI agent and decision steps, saved agents and eval judges in workspaces using these settings run on these models.'
			: 'Let AI agent and decision steps, saved agents and eval judges run on these models, with no AI resource of their own.'}
		tooltip={promptScope === 'instance'
			? 'Once turned off, their steps can only use AI resources, and those already on workspace models fail until they are changed. Workspaces with their own providers decide in their own AI settings.'
			: "Once turned off, these steps can only use AI resources, and those already on workspace models fail until they are changed. Otherwise every flow author can spend the workspace's AI budget, within the output limits above. Scripts that call the providers through the API are not restricted."}
	>
		<Toggle
			checked={workspaceModelsDisabled || instanceWorkspaceModelsOff}
			disabled={instanceWorkspaceModelsOff}
			on:change={(e) => {
				workspaceModelsDisabled = e.detail
			}}
			options={{
				right:
					promptScope === 'instance'
						? 'Turn off in workspaces using these settings'
						: 'Turn off in this workspace'
			}}
		/>
		{#if instanceWorkspaceModelsOff}
			<p class="text-xs text-secondary mt-1">Turned off in the instance AI settings.</p>
		{/if}
	</SettingCard>

	{#if promptScope === 'workspace'}
		<SettingCard
			label="Hide AI sessions"
			description="Hide AI sessions and the AI assistant buttons from every member."
			tooltip="Covers chat, code generation and completion, and AI fix. AI agent steps and the AI sandbox in flows keep working. This hides the assistant in the UI only: it does not restrict API access to the configured providers."
		>
			<Toggle
				checked={copilotDisabled}
				on:change={(e) => {
					copilotDisabled = e.detail
				}}
				options={{ right: 'Hide AI sessions in this workspace' }}
			/>
		</SettingCard>
		<SettingCard
			label="AI session backups"
			description="Back AI sessions up to the workspace's object storage, so they follow members across devices."
			tooltip="Encrypted with the workspace key, and restored on a new device or after clearing site data. Without workspace object storage, the instance's stands in if it has one and allows it; otherwise nothing is stored. Turn it off to keep sessions in the browser only."
		>
			<Toggle
				checked={sessionsStorageDisabled}
				on:change={(e) => {
					sessionsStorageDisabled = e.detail
				}}
				options={{ right: 'Do not back AI sessions up to the workspace storage' }}
			/>
		</SettingCard>
		<SettingCard
			label="AI session retention"
			description="Delete AI sessions left untouched for this many days. Empty keeps them."
			tooltip="The backup in the workspace's object storage counts from the last push that reached it. A member's browser copy counts from its last use there, and is deleted the next time that browser loads Windmill in a single tab over https. Archived sessions count too."
		>
			<div class="flex items-center gap-2">
				<div class="w-28">
					<TextInput
						inputProps={{
							type: 'number',
							min: 1,
							max: MAX_SESSIONS_RETENTION_DAYS,
							step: 1,
							placeholder: 'Forever'
						}}
						error={retentionInvalid ? `1 to ${MAX_SESSIONS_RETENTION_DAYS}` : undefined}
						bind:value={
							() => sessionsRetentionDays ?? '',
							(v) => {
								const n = typeof v === 'number' ? v : parseInt(v ?? '')
								sessionsRetentionDays = Number.isNaN(n) ? undefined : n
							}
						}
					/>
				</div>
				<span class="text-xs text-secondary">days</span>
			</div>
		</SettingCard>
	{/if}
</div>

<AIPromptsModal
	bind:open={modalOpen}
	bind:customPrompts
	onReset={resetPrompts}
	hasChanges={hasPromptsChanges}
	scope={promptScope}
/>

<!-- Not gated on `showWorkspaceOverrideEditor`: a workspace on instance defaults still has
     the hide toggle above to save. -->
<SettingsFooter
	hasUnsavedChanges={dirty}
	onSave={editCopilotConfig}
	onDiscard={discard}
	saveLabel="Save AI settings"
	disabled={isSaveDisabled()}
/>
