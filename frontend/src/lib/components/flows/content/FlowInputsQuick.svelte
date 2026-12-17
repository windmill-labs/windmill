<script lang="ts">
	import { createEventDispatcher, getContext, type Component, type Snippet } from 'svelte'
	import { Circle } from 'lucide-svelte'

	import type { StepSource, HubView } from '../pickers/model'
	import { quickAccess, quickPicks } from '../pickers/quickAccess'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import { sendUserToast } from '$lib/toast'
	import { defaultScriptLanguages, processInlineLangs } from '$lib/scripts'
	import { defaultScripts, enterpriseLicense } from '$lib/stores'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import type { SupportedLanguage } from '$lib/common'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import type { HubScriptKind, ScriptLang } from '$lib/gen'
	import DefaultScriptsInner from '$lib/components/DefaultScriptsInner.svelte'
	import GenAiQuick from './GenAiQuick.svelte'
	import FlowScriptPickerQuick from '../pickers/FlowScriptPickerQuick.svelte'
	import StepPickerRow from '../pickers/StepPickerRow.svelte'
	import QuickAccessRow from '../pickers/QuickAccessRow.svelte'
	import WorkspaceScriptPickerQuick from '../pickers/WorkspaceScriptPickerQuick.svelte'
	import PickHubScriptQuick from '../pickers/PickHubScriptQuick.svelte'
	import { useHubIntegrations } from '../pickers/hubIntegrations.svelte'
	import { appIconComponent } from '$lib/components/icons/appIcon.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { getAiChatManager } from '$lib/components/copilot/chat/aiChatManagerContext'
	import {
		canHavePreprocessor,
		canHaveTrigger,
		canHaveApproval,
		canHaveFailure
	} from '$lib/script_helpers'

	interface Props {
		selectedKind: HubScriptKind | 'preprocessor'
		source: StepSource
		hubView: HubView
		disableAi: boolean
		hasHub: boolean
		includeTriggers: boolean
		openScriptSettings?: boolean
		showWorkspace: () => void
		openHub: (view: HubView) => void
		navigation?: Snippet<[{ hub: Snippet; trigger?: Snippet; inline: string }]>
		onHighlight: (row: HTMLElement) => void
		funcDesc: string
		workspace: string
		showFlows: boolean
		selected?: string
		loading: boolean
		refreshCount: number
	}

	let {
		selectedKind,
		source,
		hubView,
		disableAi,
		hasHub,
		includeTriggers,
		openScriptSettings = false,
		showWorkspace,
		openHub,
		navigation,
		onHighlight,
		funcDesc,
		workspace,
		showFlows,
		selected,
		loading = $bindable(),
		refreshCount
	}: Props = $props()

	const roleCaps = useRoleCapabilities()
	const composeOnlyFlows = $derived($roleCaps.flows === 'compose')
	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)
	const recent = $derived(quickAccess(workspace, actingUser?.username ?? ''))
	const dispatch = createEventDispatcher()
	const aiChat = getAiChatManager()
	const aiInfo = $derived(aiChat.aiInfo)
	const customUi = getContext<FlowBuilderWhitelabelCustomUi | undefined>('customUi')

	const query = $derived(funcDesc.trim().toLowerCase())
	const quick = $derived(source === 'quick' && !query)
	const mixed = $derived(source === 'quick' && !!query)
	const hub = $derived(hasHub && (source === 'hub' || mixed))
	const inline = $derived((source === 'inline' || source === 'quick') && !composeOnlyFlows)
	const catalog = useHubIntegrations(
		() => (selectedKind === 'preprocessor' ? 'script' : selectedKind),
		() => refreshCount,
		() => hasHub && (source === 'quick' || source === 'hub'),
		() => includeTriggers
	)
	function previewLogos(names: string[]) {
		const logos: { name: string; Logo: Component }[] = []
		for (const name of names) {
			const Logo = appIconComponent(name)
			if (Logo) logos.push({ name, Logo })
			if (logos.length === 5) break
		}
		return logos
	}
	const integrationLogos = $derived(previewLogos(catalog.defaultNames))
	const triggerLogos = $derived(previewLogos(catalog.defaultTriggerNames))

	function displayLang(
		lang: SupportedLanguage | 'docker',
		kind: 'script' | 'approval' | 'trigger' | 'preprocessor' | 'failure'
	) {
		if (kind == 'trigger') {
			return canHaveTrigger(lang as SupportedLanguage)
		} else if (kind == 'script') {
			return true
		} else if (kind == 'approval') {
			return canHaveApproval(lang as SupportedLanguage)
		} else if (kind == 'preprocessor') {
			return canHavePreprocessor(lang as SupportedLanguage)
		} else if (kind == 'failure') {
			return canHaveFailure(lang as SupportedLanguage)
		}
	}

	function onGenerate(language: ScriptLang) {
		if (!aiInfo?.enabled) {
			sendUserToast(
				'Windmill AI is not enabled, you can activate it in the workspace settings',
				true
			)
			return
		}
		if (selectedKind === 'script') recent.rememberLanguage(language)
		dispatch('new', {
			kind: selectedKind,
			inlineScript: { language, kind: selectedKind, subkind: 'flow', instructions: funcDesc }
		})
	}

	const enterpriseLangs = ['mssql', 'oracledb']
	let langs = $derived(
		processInlineLangs(undefined, $defaultScripts?.order ?? Object.keys(defaultScriptLanguages))
			.map((l) => [defaultScriptLanguages[l], l])
			.filter(
				(x) => $defaultScripts?.hidden == undefined || !$defaultScripts.hidden.includes(x[1])
			) as [string, SupportedLanguage | 'docker'][]
	)

	const inlineScripts = $derived(
		inline
			? langs.filter(
					([, lang]) =>
						(!customUi?.languages || customUi.languages.includes(lang)) &&
						displayLang(lang, selectedKind)
				)
			: []
	)
	const availableScripts = $derived(
		query ? inlineScripts.filter(([label]) => label.toLowerCase().includes(query)) : inlineScripts
	)
	const languages = $derived(
		inlineScripts
			.filter(([, lang]) => $enterpriseLicense || !enterpriseLangs.includes(lang))
			.map(([, lang]) => lang)
	)
	const languageHint = $derived.by(() => {
		const examples = [...new Set(['python3', 'bun', ...languages] as const)]
			.filter((lang) => languages.includes(lang))
			.slice(0, 2)
			.map((lang) => (lang === 'bun' ? 'TypeScript' : defaultScriptLanguages[lang]))
		const remaining = languages.length - examples.length
		return examples.join(', ') + (remaining ? ` +${remaining}` : '')
	})
	const shortcuts = $derived.by(() => {
		if (!quick) return []
		if (!hasHub) return quickPicks(languages, [], recent.recent)
		const apps =
			catalog.status === 'ok'
				? catalog.names
				: recent.recent
						.filter((p) => p.kind === 'integration' && catalog.picks.allows(p.id, true))
						.map((p) => p.id)
		return quickPicks(languages, apps, recent.recent)
	})

	const showAiRows = $derived(
		inline &&
			!disableAi &&
			!!aiInfo &&
			!aiInfo.workspaceDisabled &&
			!!query &&
			(selectedKind === 'script' || selectedKind === 'trigger')
	)
	const aiSandboxHeading = 'AI Sandbox'
	const aiSandboxes = [
		{ label: 'Claude Code', subkind: 'claudesandbox' },
		{ label: 'Pi', subkind: 'pisandbox' }
	] as const
	// A query matching the heading keeps every sandbox, otherwise only the ones it names.
	const matchingAiSandboxes = $derived.by(() => {
		const matches = (term: string) => {
			const lowered = term.toLowerCase()
			return lowered.startsWith(query) || lowered.split(' ').some((w) => w.startsWith(query))
		}
		if (query.length == 0 || matches(aiSandboxHeading)) {
			return aiSandboxes
		}
		return aiSandboxes.filter((s) => matches(s.label))
	})

	const aiSandboxRows = $derived(
		mixed && inline && selectedKind === 'script' && customUi?.aiSandbox !== false
			? matchingAiSandboxes
			: []
	)
</script>

{#snippet language(label: string, lang: SupportedLanguage | 'docker', card = false)}
	<FlowScriptPickerQuick
		{card}
		kind={selectedKind}
		eeRestricted={!$enterpriseLicense && enterpriseLangs.includes(lang)}
		selected={selected === lang}
		{enterpriseLangs}
		{label}
		{lang}
		on:click={() => {
			if (selectedKind === 'script') recent.rememberLanguage(lang)
			dispatch('new', {
				kind: selectedKind,
				inlineScript: {
					language: lang == 'docker' ? 'bash' : lang,
					kind: selectedKind,
					subkind:
						lang == 'docker' ? 'docker' : selectedKind == 'preprocessor' ? 'preprocessor' : 'flow'
				}
			})
		}}
	/>
{/snippet}

{#snippet iconHint(logos: typeof integrationLogos, total: number)}
	{#if total}
		<span class="sr-only">{total} available</span>
		<span aria-hidden="true" class="flex shrink-0 items-center gap-1.5 text-secondary">
			{#each logos as { name, Logo } (name)}
				<Logo width={16} height={16} />
			{/each}
			{#if total > logos.length}
				<span>{logos.length ? '+' : ''}{total - logos.length}</span>
			{/if}
		</span>
	{/if}
{/snippet}

{#snippet integrationIcons()}
	{@render iconHint(integrationLogos, catalog.defaultNames.length)}
{/snippet}

{#snippet triggerIcons()}
	{@render iconHint(triggerLogos, catalog.defaultTriggerNames.length)}
{/snippet}

<div
	data-step-list
	id="flow-editor-flow-atoms"
	class="overflow-auto grow min-w-0 py-1 gap-1 flex flex-col {shortcuts.length
		? '-mx-2 px-2.5'
		: 'px-0.5'}"
>
	{#if shortcuts.length}
		<QuickAccessRow count={shortcuts.length} {onHighlight}>
			{#each shortcuts as { kind, id } (`${kind}/${id}`)}
				{#if kind === 'language'}
					{@const item = availableScripts.find(([, lang]) => lang === id)}
					{#if item}
						{@render language(item[0], item[1], true)}
					{/if}
				{:else}
					{@const name = integrationDisplayName(id)}
					<StepPickerRow
						value={`app/${id}`}
						label={name}
						description="Browse prebuilt steps for {name}."
						page
						card
						selected={selected === `app/${id}`}
						icon={{ icon: appIconComponent(id) ?? Circle, props: { width: 16, height: 16 } }}
						onSelect={() => openHub({ app: id })}
					/>
				{/if}
			{/each}
		</QuickAccessRow>
	{/if}
	{#if source === 'quick'}
		{@render navigation?.({
			hub: integrationIcons,
			trigger: hasHub && triggerLogos.length ? triggerIcons : undefined,
			inline: languageHint
		})}
	{/if}
	{#if !quick && (availableScripts.length || source === 'inline')}
		{#if mixed}
			<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary"
				>Inline scripts</div
			>
		{/if}
		{#if openScriptSettings}
			<div class="p-2">
				<DefaultScriptsInner small />
			</div>
		{/if}
		{#each availableScripts as [label, lang] (lang)}
			{@render language(label, lang)}
		{:else}
			<div class="px-2 py-1 text-xs text-secondary">No matching languages.</div>
		{/each}
	{/if}

	{#if aiSandboxRows.length > 0}
		<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary"
			>{aiSandboxHeading}</div
		>
		{#each aiSandboxRows as sandbox (sandbox.subkind)}
			<FlowScriptPickerQuick
				eeRestricted={false}
				selected={selected === sandbox.subkind}
				enterpriseLangs={[]}
				label={sandbox.label}
				lang={sandbox.subkind}
				on:click={() => {
					dispatch('new', {
						kind: selectedKind,
						inlineScript: {
							language: 'bun',
							kind: selectedKind,
							subkind: sandbox.subkind
						}
					})
				}}
			/>
		{/each}
	{/if}

	{#if mixed}
		<WorkspaceScriptPickerQuick
			{workspace}
			filter={funcDesc}
			kind={showFlows ? 'all' : 'script'}
			showAll={showWorkspace}
			{selected}
			on:pickScript
			on:pickFlow
			hideEmpty={hub ||
				!!navigation ||
				!!availableScripts.length ||
				!!aiSandboxRows.length ||
				showAiRows}
			{refreshCount}
		/>
	{/if}
	{#if hub && selectedKind !== 'preprocessor'}
		<PickHubScriptQuick
			{includeTriggers}
			{integrationIcons}
			{catalog}
			{recent}
			{hubView}
			{openHub}
			filter={funcDesc}
			kind={selectedKind}
			{selected}
			on:pickScript
			bind:loading
			{mixed}
			{refreshCount}
		/>
	{/if}

	{#if showAiRows && !loading}
		{#each ['TypeScript', 'Python'] as label, i (label)}
			<GenAiQuick
				{funcDesc}
				lang={label}
				selected={selected === label}
				on:click={() => onGenerate(i === 0 ? 'bun' : 'python3')}
			/>
		{/each}
	{/if}
</div>
