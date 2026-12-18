<script lang="ts">
	import { type Snippet, untrack } from 'svelte'
	import Select from './select/Select.svelte'
	import {
		fetchAvailableModels,
		AI_PROVIDERS,
		DECISION_AI_PROVIDERS,
		aiProviderDetails
	} from './copilot/lib'
	import { ResourceService, VariableService, type AIProvider, type ProviderConfig } from '$lib/gen'
	import ResourcePicker from './ResourcePicker.svelte'
	import { appIconComponent } from './icons/appIcon.svelte'
	import { aiResourceProvider, vertexPublisherProvider } from './copilot/aiResourceProvider'
	import Toggle from './Toggle.svelte'
	import { saveConfig, removeConfig, isSameAsStoredConfig } from './aiProviderStorage'
	import AIReasoningEffortPicker from './AIReasoningEffortPicker.svelte'
	import { customAiLevelsFromResource } from './copilot/reasoningRegistry'
	import { resource } from 'runed'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import AISourceSwitch from './copilot/AISourceSwitch.svelte'
	import { SourceBrowsing } from './copilot/sourceBrowsing.svelte'
	import Alert from './common/alert/Alert.svelte'
	import { getWorkspaceCopilotInfo, workspaceCopilotInfoFailed } from '$lib/aiStore'
	import { userStore } from '$lib/stores'
	import {
		WORKSPACE_MODELS_RESOURCE,
		isWorkspaceModels,
		workspaceModels
	} from './copilot/workspaceModels'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		value: ProviderConfig | undefined
		disabled?: boolean
		actions?: Snippet
		/** The workspace the surface operates on, which a session or fork editor sets to something
		 *  other than the one being navigated. Resources and the models read off them are per
		 *  workspace, so without it this offers what the wrong one holds. */
		workspace?: string | undefined
		/** Offer the decision providers (TypeSafe, Cloudflare, OpenAI) and their decision models in
		 *  place of the chat ones, for an AI decision. */
		decision?: boolean
		/** For a script's `AiProvider` input: only what the SDK's `getAiConnection` can build a client
		 *  for, so no Bedrock and no federated resource, which hold no key a script can send. */
		script?: boolean
	}

	let {
		value: _uncheckedValue = $bindable(),
		disabled = false,
		actions,
		workspace = undefined,
		decision = false,
		script = false
	}: Props = $props()

	let effectiveWorkspace = $derived(workspace ?? $operatingWorkspace ?? '')

	let value = $derived.by(() => {
		if (!_uncheckedValue || typeof _uncheckedValue !== 'object') return undefined
		return _uncheckedValue
	})

	let loading = $state(false)
	let availableModels = $state<string[]>([])
	let filterText = $state('')

	// Keyed by provider *and* path: two `customai` resources point at different base URLs, so they
	// do not share a model list.
	let modelsCache = new Map<string, string[]>()

	// The resource picker offers every provider type at once and the pick is what names the kind.
	// One list for the component's life: it is what the picker queries with.
	const offeredProviders = Object.keys(
		untrack(() => decision) ? DECISION_AI_PROVIDERS : AI_PROVIDERS
	).filter((p) => !untrack(() => script) || p !== 'aws_bedrock')
	// Federated resources authenticate a provider without a key of their own.
	const providerResourceTypes = [
		...offeredProviders,
		...(offeredProviders.includes('anthropic') && !untrack(() => script)
			? ['anthropic_federated']
			: []),
		// Gemini decisions are served by the Gemini API only, never by Vertex.
		...(offeredProviders.includes('googleai') && !untrack(() => decision || script)
			? ['vertex_ai_federated']
			: [])
	].join(',')

	if (!_uncheckedValue) {
		_uncheckedValue = {
			kind: untrack(() => decision) ? 'typesafe' : 'openai',
			resource: '',
			model: ''
		}
	}

	let useAsDefault = $derived(isSameAsStoredConfig(value))

	// Workspace models: the step runs on the workspace AI settings through the AI proxy.
	let onWorkspace = $derived(isWorkspaceModels(value?.resource))
	const browsing = new SourceBrowsing(() => onWorkspace)
	// The resource the step runs on, and the one whose models the AI resource side lists.
	let pickedPath = $derived(
		onWorkspace ? undefined : resourceValueToPath(value?.resource) || undefined
	)
	let listedPath = $derived(browsing.resource?.path ?? pickedPath)
	let listedKind = $derived(browsing.resource?.provider ?? value?.kind)
	// Whether the resource side lists the step's own resource, whose model it then shows picked.
	let listsPicked = $derived(!onWorkspace && listedPath === pickedPath)
	let workspaceInfo = $derived(
		effectiveWorkspace ? getWorkspaceCopilotInfo(effectiveWorkspace) : undefined
	)
	// The reasoning levels a Custom AI step's resource translates: the server lists the AI
	// settings' own, and the step's own resource is read here, since its author can read it.
	const customAiResource = resource(
		() =>
			value?.kind === 'customai' && pickedPath && effectiveWorkspace
				? { workspace: effectiveWorkspace, path: pickedPath }
				: undefined,
		async (source, _, { signal }) => {
			if (!source) return undefined
			const resourceValue = await ResourceService.getResourceValue(source).catch(() => undefined)
			if (signal.aborted) throw new DOMException('superseded', 'AbortError')
			return { path: source.path, levels: customAiLevelsFromResource(resourceValue) }
		}
	)
	let customAiLevels = $derived(
		onWorkspace
			? workspaceInfo?.customAiReasoningLevels
			: customAiResource.current?.path === pickedPath
				? customAiResource.current?.levels
				: undefined
	)
	// The workspace turned workspace models off for flows and agents: only AI resources are offered.
	let workspaceOff = $derived(workspaceInfo?.workspaceModelsDisabled === true)
	let viewWorkspace = $derived(!workspaceOff && browsing.showsWorkspace)
	let workspaceFailed = $derived(
		!workspaceInfo && !!effectiveWorkspace && workspaceCopilotInfoFailed(effectiveWorkspace)
	)
	let workspaceLoading = $derived(!workspaceInfo && !!effectiveWorkspace && !workspaceFailed)
	let offeredWorkspaceModels = $derived(
		workspaceModels(workspaceInfo, decision).filter((m) => !script || m.provider !== 'aws_bedrock')
	)
	const modelKey = (provider: string, model: string) => `${provider}:${model}`

	let savedWorkspaceModel = $derived(
		onWorkspace && value?.model
			? offeredWorkspaceModels.find((m) => m.provider === value.kind && m.model === value.model)
			: undefined
	)
	// A saved pick the workspace no longer offers stays shown, flagged, rather than swapped.
	let savedProblem = $derived.by((): { title: string; body: string } | undefined => {
		if (!onWorkspace || !value?.model || !workspaceInfo) return undefined
		if (!savedWorkspaceModel) {
			return {
				title: 'Not enabled in the AI settings',
				body: 'Runs of this step fail until you pick another model or an admin enables it again.'
			}
		}
		if (savedWorkspaceModel.unavailable) {
			return {
				title: `${aiProviderDetails(savedWorkspaceModel.provider).label} models need an AI resource`,
				body: 'Runs of this step fail until you pick another model or use an AI resource.'
			}
		}
		return undefined
	})

	let workspaceItems = $derived.by(() => {
		const list = offeredWorkspaceModels.map((m) => ({
			label: m.model,
			value: modelKey(m.provider, m.model),
			subtitle: m.unavailable,
			disabled: !!m.unavailable,
			group: aiProviderDetails(m.provider).label
		}))
		// Providers with nothing to pick go last; the sort is stable, so the rest keep their order.
		const usable = new Set(list.filter((item) => !item.disabled).map((item) => item.group))
		list.sort((a, b) => Number(!usable.has(a.group)) - Number(!usable.has(b.group)))
		if (onWorkspace && value?.model && !savedWorkspaceModel) {
			const group = aiProviderDetails(value.kind).label
			// Next to its provider's models: the select groups adjacent items only.
			const after = list.findLastIndex((item) => item.group === group)
			list.splice(after === -1 ? list.length : after + 1, 0, {
				label: value.model,
				value: modelKey(value.kind, value.model),
				subtitle: workspaceFailed ? undefined : 'Not enabled',
				disabled: false,
				group
			})
		}
		return list
	})

	// The proxy forwards a decision without the limit: its answers are typed values, not text.
	let outputLimit = $derived(
		onWorkspace && value?.model && !decision
			? workspaceInfo?.maxTokensPerModel?.[modelKey(value.kind, value.model)]
			: undefined
	)

	function pickWorkspaceModel(key: string | undefined) {
		if (!value || !key) return
		const split = key.indexOf(':')
		const kind = key.slice(0, split) as AIProvider
		if (value.kind !== kind) value.reasoning_effort = undefined
		value.kind = kind
		value.resource = WORKSPACE_MODELS_RESOURCE
		value.model = key.slice(split + 1)
		browsing.stop()
	}

	function pickResourceModel(model: string | undefined) {
		if (!value || !model || !listedPath || !listedKind) return
		if (value.kind !== listedKind) value.reasoning_effort = undefined
		value.kind = listedKind
		value.resource = pathToResourceValue(listedPath) ?? ''
		value.model = model
		browsing.stop()
	}

	// Reactive items for the Select component
	let items = $derived.by(() => {
		const r = availableModels.map((model) => ({
			label: model,
			value: model
		}))
		if (listsPicked && value?.model && !availableModels.find((model) => model === value.model)) {
			r.push({
				label: value.model,
				value: value.model
			})
		}
		return r
	})

	// A decision provider's models are the ones Windmill knows: none has a listing of its decision
	// models, and an OpenAI resource's lists its chat models.
	function defaultModels(provider: AIProvider): string[] {
		return decision
			? ((DECISION_AI_PROVIDERS as Record<string, { defaultModels: string[] }>)[provider]
					?.defaultModels ?? [])
			: aiProviderDetails(provider).defaultModels
	}

	async function loadModels(provider: AIProvider, resourcePath: string, signal?: AbortSignal) {
		if (decision) {
			availableModels = defaultModels(provider)
			loading = false
			return
		}

		loading = true
		const cacheKey = `${effectiveWorkspace}:${provider}:${resourcePath}`
		if (modelsCache.has(cacheKey)) {
			availableModels = modelsCache.get(cacheKey) || []
			loading = false
			return
		}

		try {
			const models = await fetchAvailableModels(resourcePath, effectiveWorkspace, provider, signal)
			if (signal?.aborted) {
				return
			}
			availableModels = models
			modelsCache.set(cacheKey, models)
		} catch (e) {
			if (signal?.aborted) {
				return
			}
			// Fall back to default models for this provider
			availableModels = defaultModels(provider)
		} finally {
			if (!signal?.aborted) {
				loading = false
			}
		}
	}

	let latestPick = 0

	/** The provider a Vertex federated resource serves, Claude or Gemini depending on its base
	 *  URL, which can be a variable. When the URL names no publisher, a Vertex provider already
	 *  chosen is kept rather than guessed over. */
	async function vertexResourceProvider(path: string): Promise<AIProvider> {
		const workspace = effectiveWorkspace
		let baseUrl = await ResourceService.getResourceValue({ workspace, path })
			.then((v) => (v as Record<string, any> | undefined)?.base_url)
			.catch(() => undefined)
		if (typeof baseUrl === 'string' && baseUrl.startsWith('$var:')) {
			baseUrl = await VariableService.getVariableValue({
				workspace,
				path: baseUrl.substring('$var:'.length)
			}).catch(() => undefined)
		}
		const current = value?.kind
		return (
			vertexPublisherProvider(baseUrl) ??
			(current === 'anthropic' || current === 'googleai' ? current : 'googleai')
		)
	}

	/**
	 * A picked resource is browsed: its models are listed, and picking one writes the resource with
	 * it. Its kind is read off the pick rather than off an effect on the picker's `valueType`, which
	 * also resolves for the value the field was opened on.
	 */
	let resolvingPath = $state<string | undefined>(undefined)

	async function onResourcePicked(path: string | undefined, type: string | undefined) {
		const pick = ++latestPick
		// An empty type is the placeholder the picker keeps for a saved path it could not find. It
		// says nothing about the provider.
		const provider =
			type === 'vertex_ai_federated' && path
				? await vertexResourceProvider(path)
				: aiResourceProvider(type)
		// A later pick, or a switch since, owns what is shown.
		if (pick !== latestPick) return
		resolvingPath = undefined
		if (!path || !provider || !offeredProviders.includes(provider)) return
		if (path === pickedPath && provider === value?.kind) {
			browsing.stop()
		} else {
			browsing.browseResource(path, provider)
		}
	}

	// Helper functions to handle $res: prefix like ObjectResourceInput does
	function isResource(resourceValue: any): boolean {
		return (
			typeof resourceValue === 'string' &&
			resourceValue.length >= '$res:'.length &&
			resourceValue.startsWith('$res:')
		)
	}

	function resourceValueToPath(resourceValue: any): string | undefined {
		if (isResource(resourceValue)) {
			return resourceValue.substring('$res:'.length)
		}
		return resourceValue
	}

	function pathToResourceValue(path: string | undefined): string | undefined {
		if (path == undefined) {
			return undefined
		} else {
			return `$res:${path}`
		}
	}

	// Reload models when provider or resourcePath changes
	$effect(() => {
		const abortController = new AbortController()
		const provider = listedKind
		const resourcePath = listedPath

		filterText = ''

		if (viewWorkspace) {
			return
		}
		if (provider && resourcePath) {
			loadModels(provider, resourcePath, abortController.signal)
		} else {
			availableModels = provider ? defaultModels(provider) : []
			loading = false
		}

		return () => {
			abortController.abort()
		}
	})

	$effect(() => {
		if (useAsDefault && value && value.kind && value.resource && value.model) {
			saveConfig(value)
		}
	})
</script>

{#snippet providerIcon(provider: string | undefined)}
	{@const Icon = appIconComponent(provider)}
	{#if Icon}
		<span class="shrink-0 text-secondary">
			<Icon height="14px" width="14px" size={14} />
		</span>
	{/if}
{/snippet}

{#snippet workspaceSelectedIcon()}
	{@render providerIcon(value?.kind)}
{/snippet}

<div class="w-full flex flex-col gap-3 border rounded-md p-4">
	{#if !workspaceOff}
		<AISourceSwitch
			onWorkspace={viewWorkspace}
			onSelect={(toWorkspace) => {
				// A resource lookup still in flight must not pull the view back.
				latestPick++
				resolvingPath = undefined
				browsing.show(toWorkspace)
			}}
			{disabled}
		/>
	{:else if onWorkspace}
		<Alert type="error" size="xs" title="Workspace models are turned off for flows and agents">
			This step runs on {value?.model || 'a model'} from the workspace, which the AI settings turned
			off. Runs of this step fail until you pick an AI resource.
		</Alert>
	{/if}

	{#if viewWorkspace}
		{#if workspaceFailed}
			<Alert type="warning" size="xs" title="Couldn't read the AI settings">
				The model list is unavailable. Reload the page to try again.
			</Alert>
		{/if}
		{@const nothingOffered = !!workspaceInfo && offeredWorkspaceModels.length === 0}
		{#if nothingOffered}
			<Alert
				type="info"
				size="xs"
				title={decision
					? `${DECISION_AI_PROVIDERS.openai.defaultModels[0]} is not enabled in the AI settings`
					: 'No models enabled in the AI settings'}
			>
				{@const what = decision ? 'it' : 'one'}
				{#if $userStore?.is_admin}
					Enable {what} in the
					<a href="/workspace_settings?tab=ai&workspace={effectiveWorkspace}">AI settings</a>, or
					use an AI resource.
				{:else}
					Ask an admin to enable {what} in the AI settings, or use an AI resource.
				{/if}
			</Alert>
		{/if}
		<!-- A saved model stays shown with its warning even when nothing else is offered. -->
		{#if !nothingOffered || value?.model}
			<div class="flex flex-col gap-1">
				<span class="text-xs font-normal text-secondary">Model</span>
				<Select
					items={workspaceItems}
					groupBy={(item) => item.group}
					bind:value={
						() => (onWorkspace && value?.model ? modelKey(value.kind, value.model) : undefined),
						(v) => pickWorkspaceModel(v)
					}
					placeholder="Select model"
					{disabled}
					loading={workspaceLoading}
					error={!!savedProblem}
					clearable={false}
					noItemsMsg="No models available"
					inputLeadingSnippet={onWorkspace && value?.model ? workspaceSelectedIcon : undefined}
					itemButtonWrapperClasses="flex items-center gap-2"
				>
					{#snippet startSnippet({ item })}
						{@render providerIcon(String(item.value).split(':')[0])}
					{/snippet}
				</Select>
				{#if outputLimit}
					<span class="text-2xs text-secondary">
						Up to {outputLimit.toLocaleString('en-US')} output tokens, set in the AI settings.
					</span>
				{/if}
			</div>
			{#if savedProblem}
				<Alert type="error" size="xs" title={savedProblem.title}>{savedProblem.body}</Alert>
			{/if}
		{/if}
	{:else}
		<div class="flex flex-col gap-1">
			<span class="text-xs font-normal text-secondary">Resource</span>
			<!-- No auto-select: this picker spans every provider type, so a single candidate means "the
		     only AI resource in the workspace" rather than "the only one of the kind this agent uses".
		     Taking it would redefine the agent's provider and drop its model, on open and unasked. -->
			<ResourcePicker
				bind:value={
					() => resolvingPath ?? listedPath,
					(v) => {
						// Held until `onResourcePicked` knows its provider, since the picker reads it back.
						resolvingPath = v
						// Clearing it is a pick of its own.
						if (!v && value && !onWorkspace) {
							value.resource = ''
							browsing.stop()
						}
					}
				}
				resourceType={providerResourceTypes}
				{disabled}
				{workspace}
				placeholder="Select an AI provider resource"
				selectFirst={false}
				onValueChange={onResourcePicked}
			/>
		</div>

		<div class="flex flex-col gap-1">
			<span class="text-xs font-normal text-secondary">Model</span>
			<Select
				{items}
				bind:value={() => (listsPicked ? value?.model : undefined), (v) => pickResourceModel(v)}
				placeholder="Select model"
				disabled={disabled || !listedKind || !listedPath}
				onCreateItem={(r) => {
					availableModels.push(r)
					pickResourceModel(r)
				}}
				createText="Press enter to use custom model"
				{loading}
				clearable={false}
				noItemsMsg={'No models available'}
				bind:filterText
			/>
		</div>
	{/if}

	<!-- A script gets the effort in `llm` but the SDK applies none, so the picker offers none. -->
	{#if value?.model && !decision && !script && (viewWorkspace ? onWorkspace : listsPicked)}
		<div class="flex flex-col gap-1">
			<span class="text-xs font-normal text-secondary">Reasoning effort</span>
			<AIReasoningEffortPicker
				bind:value={() => value?.reasoning_effort, (v) => value && (value.reasoning_effort = v)}
				providerConfig={value}
				customAi={customAiLevels}
				{disabled}
			/>
		</div>
	{/if}

	<!-- The default seeds new agents, which a decision provider cannot run. -->
	{#if !decision && !script}
		<div class="flex justify-end">
			<Toggle
				disabled={disabled || !value?.kind || !value?.resource || !value?.model}
				bind:checked={useAsDefault}
				options={{ right: 'Use as personal default for other new agents' }}
				size="xs"
				on:change={(e) => {
					if (!e.detail) {
						removeConfig()
					} else {
						saveConfig(value)
					}
				}}
			/>
		</div>
	{/if}

	{@render actions?.()}
</div>
