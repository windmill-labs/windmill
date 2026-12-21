<script lang="ts">
	import { createEventDispatcher, getContext, type Component, type Snippet } from 'svelte'
	import { Circle, ExternalLink } from 'lucide-svelte'

	import type { StepSource } from '../pickers/model'
	import { quickAccess, quickPicks } from '../pickers/quickAccess'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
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
	import HubApproval from '../pickers/HubApproval.svelte'
	import QuickAccessRow from '../pickers/QuickAccessRow.svelte'
	import WorkspaceScriptPickerQuick, {
		type WorkspaceAgents
	} from '../pickers/WorkspaceScriptPickerQuick.svelte'
	import PickHubScriptQuick from '../pickers/PickHubScriptQuick.svelte'
	import { useHubIntegrations } from '../pickers/hubIntegrations.svelte'
	import { appIconComponent } from '$lib/components/icons/appIcon.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { getAiChatManager } from '$lib/components/copilot/chat/aiChatManagerContext'
	import { useSessionPermissions } from '$lib/components/sessions/sessionPermissions.svelte'
	import { Button, Skeleton } from '$lib/components/common'
	import {
		canHavePreprocessor,
		canHaveTrigger,
		canHaveApproval,
		canHaveFailure
	} from '$lib/script_helpers'

	interface Props {
		selectedKind: HubScriptKind | 'preprocessor'
		source: StepSource
		app?: string
		disableAi: boolean
		hasHub: boolean
		includeTriggers: boolean
		includeApprovals: boolean
		includeFailures: boolean
		openScriptSettings?: boolean
		showWorkspace: () => void
		openIntegration: (app: string) => void
		navigation?: Snippet<[{ hub: Snippet; inline: string }]>
		onHighlight: (row: HTMLElement) => void
		funcDesc: string
		workspace: string
		showFlows: boolean
		workspaceAgents?: WorkspaceAgents
		selected?: string
		loading: boolean
		refreshCount: number
	}

	let {
		selectedKind,
		source,
		app,
		disableAi,
		hasHub,
		includeTriggers,
		includeApprovals,
		includeFailures,
		openScriptSettings = false,
		showWorkspace,
		openIntegration,
		navigation,
		onHighlight,
		funcDesc,
		workspace,
		showFlows,
		workspaceAgents,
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
	const home = $derived(source === 'quick' && selectedKind === 'script')
	const approvals = $derived(source === 'quick' && selectedKind === 'approval')
	const mixed = $derived(home && !!query)
	const hub = $derived(hasHub && (source === 'hub' || mixed || approvals))
	let workspaceLoading = $state(true)
	let hubLoading = $state(true)
	$effect(() => {
		loading = ((mixed || approvals) && workspaceLoading) || (hub && hubLoading)
	})
	const inline = $derived((source === 'inline' || source === 'quick') && !composeOnlyFlows)
	const integrationKinds = $derived.by(() => {
		const kinds: HubScriptKind[] = []
		if (includeTriggers) kinds.push('trigger')
		if (includeApprovals) kinds.push('approval')
		if (includeFailures) kinds.push('failure')
		if (selectedKind !== 'preprocessor') kinds.push(selectedKind)
		return kinds
	})
	const catalog = useHubIntegrations(
		() => integrationKinds,
		() => refreshCount,
		() => hasHub && (source === 'quick' || source === 'hub')
	)
	let logoSpace = $state(0)
	const integrationLogos = $derived.by(() => {
		// Reserve room for the remaining count and 16px per logo plus its 6px gap.
		const limit = Math.min(5, Math.floor((logoSpace - 40) / 22))
		const logos: { name: string; title: string; Logo: Component }[] = []
		for (const name of catalog.defaultNames) {
			if (logos.length >= limit) break
			const Logo = appIconComponent(name)
			if (Logo) logos.push({ name, title: integrationDisplayName(name), Logo })
		}
		return logos
	})
	const integrationSummary = $derived.by(() => {
		const total = catalog.defaultNames.length
		if (!integrationLogos.length) return `${total} integrations available`
		const shown = new Intl.ListFormat('en', { type: 'conjunction' }).format(
			integrationLogos.map(({ title }) => title)
		)
		return `${total} integrations, including ${shown}`
	})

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

	function onGenerate(language: ScriptLang, instructions = funcDesc) {
		if (!canGenerate || !instructions.trim()) return
		if (selectedKind === 'script') recent.rememberLanguage(language)
		dispatch('new', {
			kind: selectedKind,
			inlineScript: { language, kind: selectedKind, subkind: 'flow', instructions }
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
		composeOnlyFlows
			? []
			: langs.filter(
					([, lang]) =>
						(!customUi?.languages || customUi.languages.includes(lang)) &&
						displayLang(lang, selectedKind)
				)
	)
	const availableScripts = $derived(
		!inline
			? []
			: query
				? inlineScripts.filter(([label]) => label.toLowerCase().includes(query))
				: inlineScripts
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
		if (!home || query) return []
		if (!hasHub) return quickPicks(languages, [], recent.recent)
		const apps =
			catalog.status === 'ok'
				? catalog.names
				: recent.recent
						.filter((p) => p.kind === 'integration' && catalog.picks.allows(p.id, true))
						.map((p) => p.id)
		return quickPicks(languages, apps, recent.recent)
	})

	const aiEnabled = $derived(
		!disableAi &&
			customUi?.editorBar?.aiGen !== false &&
			!!aiInfo?.enabled &&
			!aiInfo.workspaceDisabled &&
			!actingUser?.non_member &&
			$roleCaps.flows === 'full' &&
			$roleCaps.code &&
			$roleCaps.run
	)
	const permissions = useSessionPermissions(() =>
		aiEnabled && (hub || query) ? workspace : undefined
	)
	const canGenerate = $derived(
		aiEnabled && permissions.canOpenEditor('flow') && !permissions.moveStarted
	)
	const aiLanguages = $derived(languages.filter((lang) => lang === 'bun' || lang === 'python3'))
	const showAiRows = $derived(
		inline &&
			canGenerate &&
			!!query &&
			aiLanguages.length > 0 &&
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
		mixed && inline && customUi?.aiSandbox !== false ? matchingAiSandboxes : []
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

{#snippet integrationIcons()}
	{@const total = catalog.defaultNames.length}
	{#if total}
		<HubApproval compact />
		<span class="sr-only">{integrationSummary}</span>
		<span
			aria-hidden="true"
			bind:clientWidth={logoSpace}
			class="wm-page-in flex min-w-0 flex-1 items-center justify-end gap-1.5 text-secondary"
		>
			{#each integrationLogos as { name, title, Logo } (name)}
				<span class="flex" {title}><Logo width={16} height={16} /></span>
			{/each}
			{#if total > integrationLogos.length}
				<span>{integrationLogos.length ? '+' : ''}{total - integrationLogos.length}</span>
			{/if}
		</span>
	{:else if catalog.status === 'loading'}
		<span class="ml-auto w-32" aria-hidden="true"><Skeleton mounted layout={[[1]]} /></span>
	{/if}
{/snippet}

{#snippet workspaceResults()}
	<WorkspaceScriptPickerQuick
		{workspace}
		{includeTriggers}
		{showFlows}
		{workspaceAgents}
		bind:loading={workspaceLoading}
		filter={funcDesc}
		kind={approvals ? 'approval' : 'all'}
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
{/snippet}

<div
	data-step-list
	aria-busy={loading}
	id="flow-editor-flow-atoms"
	class="overflow-auto grow min-w-0 py-1 gap-1 flex flex-col {mixed ? 'group/mixed' : ''} {app ||
	approvals
		? '[@media(max-height:544px)]:gap-0'
		: ''} {shortcuts.length ? '-mx-2 px-2.5' : 'px-0.5'}"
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
						onSelect={() => openIntegration(id)}
					/>
				{/if}
			{/each}
		</QuickAccessRow>
	{/if}
	{#if approvals}
		{@render workspaceResults()}
	{:else if home}
		{@render navigation?.({ hub: integrationIcons, inline: languageHint })}
	{/if}
	{#if (!home || query) && (availableScripts.length || source === 'inline')}
		{#if mixed || approvals}
			<h3
				class="h-6 shrink-0 px-3 flex items-center justify-between gap-2 text-xs font-normal text-secondary"
			>
				{approvals ? 'New script from a template' : 'New script'}
				{#if approvals}
					<Button
						variant="subtle"
						unifiedSize="xs"
						btnClasses="px-1 gap-1 font-normal"
						href="https://www.windmill.dev/docs/flows/flow_approval"
						target="_blank"
						rel="noopener noreferrer"
						endIcon={{ icon: ExternalLink, props: { size: 12 } }}
					>
						How resuming works
					</Button>
				{/if}
			</h3>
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
		{@render workspaceResults()}
	{/if}
	{#if hub && selectedKind !== 'preprocessor'}
		<PickHubScriptQuick
			aiLanguages={canGenerate && !mixed ? aiLanguages : []}
			{onGenerate}
			{integrationKinds}
			{catalog}
			{recent}
			{app}
			{openIntegration}
			filter={funcDesc}
			kind={selectedKind}
			{selected}
			on:pickScript
			bind:loading={hubLoading}
			{mixed}
			{refreshCount}
		/>
	{/if}

	{#if showAiRows && !loading}
		{#each aiLanguages as lang (lang)}
			{@const label = lang === 'bun' ? 'TypeScript' : 'Python'}
			<GenAiQuick
				{funcDesc}
				lang={label}
				selected={selected === label}
				on:click={() => onGenerate(lang)}
			/>
		{/each}
	{/if}
</div>
