<script module lang="ts">
	let cachedOwners: Record<string, string[]> = {}
	let cachedIntegrations: string[] = []
</script>

<script lang="ts">
	import { sendUserToast } from '$lib/toast'
	import FlowScriptPickerQuick from '../pickers/FlowScriptPickerQuick.svelte'
	import { defaultScriptLanguages, processInlineLangs } from '$lib/scripts'
	import { defaultScripts, enterpriseLicense, hubBaseUrlStore } from '$lib/stores'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { useHubPicks } from '$lib/hubPicks'
	import type { SupportedLanguage } from '$lib/common'
	import { createEventDispatcher, getContext } from 'svelte'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import type { Script, ScriptLang } from '$lib/gen'
	import ListFiltersQuick from '$lib/components/home/ListFiltersQuick.svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { ChevronDown, ChevronUp, ExternalLink, Folder, User, X } from 'lucide-svelte'
	import { fade } from 'svelte/transition'
	import { flip } from 'svelte/animate'
	import { Button } from '$lib/components/common'
	import { SettingsIcon } from 'lucide-svelte'
	import DefaultScriptsInner from '$lib/components/DefaultScriptsInner.svelte'
	import GenAiQuick from './GenAiQuick.svelte'
	import TopLevelNode, { type PickerChoice } from '../pickers/TopLevelNode.svelte'
	import { getAiChatManager } from '$lib/components/copilot/chat/aiChatManagerContext'
	import {
		canHavePreprocessor,
		canHaveTrigger,
		canHaveApproval,
		canHaveFailure
	} from '$lib/script_helpers'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()
	const composeOnlyFlows = $derived($roleCaps.flows === 'compose')
	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)

	const dispatch = createEventDispatcher()

	interface Props {
		summary?: string | undefined
		matches: PickerChoice[]
		filterMode: 'inline' | 'only' | 'hidden'
		onFilterPicked?: () => void
		toolMode: boolean
		selectedByKeyboard: number
		disableAi?: boolean
		preFilter?: 'all' | 'workspace' | 'hub'
		funcDesc: string
		loading?: boolean
		kind: 'trigger' | 'script' | 'preprocessor' | 'failure' | 'approval'
		selectedKind?: 'script' | 'flow' | 'approval' | 'trigger' | 'preprocessor' | 'failure'
		displayPath?: boolean
		refreshCount?: number
	}

	let {
		summary = undefined,
		matches,
		filterMode,
		onFilterPicked,
		toolMode,
		selectedByKeyboard = $bindable(),
		disableAi = false,
		preFilter = 'hub',
		funcDesc,
		loading = $bindable(false),
		kind,
		selectedKind = kind,
		displayPath = false,
		refreshCount = 0
	}: Props = $props()

	const aiChat = getAiChatManager()
	const aiInfo = $derived(aiChat.aiInfo)

	let owners: string[] = $state([])
	if ($operatingWorkspace && cachedOwners?.[$operatingWorkspace]) {
		owners = cachedOwners[$operatingWorkspace]
	}
	let filteredWorkspaceItems: (Script & { marked?: string })[] = $state([])

	let selected: { kind: 'owner' | 'integrations'; name: string | undefined } | undefined =
		$state(undefined)

	let integrations: string[] = $state(cachedIntegrations)

	let customUi: undefined | FlowBuilderWhitelabelCustomUi = getContext('customUi')

	function displayLang(
		lang: SupportedLanguage | 'docker',
		kind: 'script' | 'flow' | 'approval' | 'trigger' | 'preprocessor' | 'failure'
	) {
		if (kind == 'trigger') {
			return canHaveTrigger(lang as SupportedLanguage)
		} else if (kind == 'script') {
			return true
		} else if (kind == 'approval') {
			return canHaveApproval(lang as SupportedLanguage)
		} else if (kind == 'flow') {
			return false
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
		dispatch('new', {
			kind: selectedKind,
			inlineScript: {
				language,
				kind: selectedKind,
				subkind: 'flow',
				summary,
				instructions: funcDesc
			}
		})
	}

	let openScriptSettings = $state(false)

	let allLanguages = $state(false)
	const enterpriseLangs = ['mssql', 'oracledb']
	const languageQuery = $derived(funcDesc.trim().toLowerCase())
	const browseCode = $derived(
		selectedKind === 'script' &&
			['', 'code', 'write code', 'run a script', 'run script', 'inline script'].includes(
				languageQuery
			)
	)
	const availableScripts = $derived.by(() => {
		if (composeOnlyFlows || selected || preFilter !== 'all') return []
		return langs.filter(
			([label, lang]) =>
				(!customUi?.languages || customUi.languages.includes(lang)) &&
				(browseCode ||
					lang === languageQuery ||
					label.toLowerCase().includes(languageQuery) ||
					(lang === 'bun' && ['ts', 'js', 'javascript'].includes(languageQuery))) &&
				displayLang(lang, selectedKind)
		)
	})
	const compactLanguages = $derived(browseCode && availableScripts.length > 5)
	const inlineScripts = $derived(
		compactLanguages && !allLanguages ? availableScripts.slice(0, 4) : availableScripts
	)

	// Mouse and keyboard share this one index, so rows report hover on mousemove rather than
	// mouseenter: arrow keys scroll the list, which slides a row under a stationary cursor and
	// fires mouseenter, which would otherwise hijack the selection mid-navigation.
	function hover(index: number) {
		selectedByKeyboard = index
	}

	let langs = $derived(
		processInlineLangs(undefined, $defaultScripts?.order ?? Object.keys(defaultScriptLanguages))
			.map((l) => [defaultScriptLanguages[l], l])
			.filter(
				(x) => $defaultScripts?.hidden == undefined || !$defaultScripts.hidden.includes(x[1])
			) as [string, SupportedLanguage | 'docker'][]
	)
	const showAiActions = $derived(
		!disableAi &&
			!!aiInfo?.enabled &&
			!aiInfo.workspaceDisabled &&
			!composeOnlyFlows &&
			funcDesc.trim().length > 0 &&
			kind != 'failure' &&
			kind != 'preprocessor' &&
			(selectedKind == 'script' || selectedKind == 'trigger') &&
			preFilter == 'all'
	)
	const aiSandboxHeading = 'AI Sandbox'
	const aiSandboxes = [
		{ label: 'Claude Code', subkind: 'claudesandbox' },
		{ label: 'Pi', subkind: 'pisandbox' }
	] as const
	// A query matching the heading keeps every sandbox, otherwise only the ones it names.
	let matchingAiSandboxes = $derived.by(() => {
		const query = funcDesc?.trim().toLowerCase() ?? ''
		const matches = (term: string) => {
			const lowered = term.toLowerCase()
			return lowered.startsWith(query) || lowered.split(' ').some((w) => w.startsWith(query))
		}
		if (query.length == 0 || matches(aiSandboxHeading)) {
			return aiSandboxes
		}
		return aiSandboxes.filter((s) => matches(s.label))
	})
	// Gates the AI Sandbox rows and their slots in the index space; both must agree or arrow keys
	// land on an index that renders nothing.
	let aiSandboxRows = $derived(
		selectedKind === 'script' &&
			!disableAi &&
			(toolMode || funcDesc.trim().length > 0) &&
			preFilter === 'all' &&
			!selected &&
			customUi?.aiSandbox != false &&
			!composeOnlyFlows
			? matchingAiSandboxes
			: []
	)

	const hubPicks = useHubPicks()
	let showHub = $derived($hubPicks.hub)

	// Every result row lives in one keyboard index space, and hovering a row moves that index, so
	// mouse and keyboard can never highlight two different rows. Offsets follow the render order.
	let inlineOffset = $derived(matches.length)
	let workspaceOffset = $derived(inlineOffset + inlineScripts.length)
	let aiSandboxOffset = $derived(workspaceOffset + (filteredWorkspaceItems?.length ?? 0))
	let hubOffset = $derived(aiSandboxOffset + aiSandboxRows.length)
</script>

<div class="flex flex-row grow min-w-0 divide-x relative bg-surface-tertiary rounded-md">
	{#if selectedKind !== 'preprocessor' && filterMode !== 'hidden'}
		<div
			class="h-full overflow-auto p-2 shrink-0 gap-1 flex flex-col {filterMode === 'only'
				? 'w-full'
				: 'w-36'}"
		>
			{#if ['script', 'trigger', 'approval', 'preprocessor', 'failure'].includes(selectedKind)}
				{#if (preFilter === 'all' && owners.length > 0) || preFilter === 'workspace'}
					{#if preFilter !== 'workspace'}
						<div class="pb-0 text-2xs font-normal text-secondary ml-2">Folders</div>
					{/if}

					{#if owners.length > 0}
						{#each owners as owner (owner)}
							<div
								in:fade={{ duration: 50 }}
								animate:flip={{ duration: 100 }}
								class="w-full px-0.5"
							>
								<Button
									selected={owner === selected?.name}
									onClick={() => {
										selected = selected?.name == owner ? undefined : { kind: 'owner', name: owner }
										selectedByKeyboard = 0
										onFilterPicked?.()
									}}
									variant="subtle"
									unifiedSize="sm"
									btnClasses="justify-start h-auto min-h-7 py-1"
									startIcon={{
										icon: owner.startsWith('f/') ? Folder : User,
										props: { width: 14, height: 14 }
									}}
									title={owner.slice(2)}
								>
									<span class="break-words whitespace-normal text-left">{owner.slice(2)}</span>
								</Button>
							</div>
						{/each}
						<div class="pb-1"></div>
					{:else}
						<div class="text-2xs text-primary font-normal text-center py-3 px-3 items-center">
							No items found.
						</div>
					{/if}
				{/if}

				{#if showHub && (preFilter === 'hub' || preFilter === 'all')}
					{#if preFilter == 'all'}
						<div class="pb-0 text-2xs font-normal text-secondary ml-2 pt-1">Integrations</div>
					{/if}
					<ListFiltersQuick
						on:selected={() => {
							filteredWorkspaceItems = []
							selectedByKeyboard = 0
							onFilterPicked?.()
						}}
						filters={integrations}
						bind:selectedFilter={selected}
						resourceType
					/>
					{#if !selected && customUi?.suggestIntegration != false}
						<div class="pl-2 py-1">
							<a
								href={`${$hubBaseUrlStore}?suggest_integration=true`}
								target="_blank"
								class="text-2xs flex flex-row items-center gap-1"
								>Suggest integration <ExternalLink class="size-3" />
							</a>
						</div>
					{/if}
				{/if}
			{:else if selectedKind === 'flow'}
				{#if owners.length > 0}
					{#each owners as owner (owner)}
						<div in:fade={{ duration: 50 }} animate:flip={{ duration: 100 }}>
							<Button
								selected={owner === selected?.name}
								variant="subtle"
								unifiedSize="sm"
								btnClasses="justify-start"
								startIcon={{
									icon: owner.startsWith('f/') ? Folder : User
								}}
								onClick={() => {
									selected = selected?.name == owner ? undefined : { kind: 'owner', name: owner }
									selectedByKeyboard = 0
									onFilterPicked?.()
								}}
							>
								{owner.slice(2)}
							</Button>
						</div>
					{/each}
				{:else if filterMode === 'only'}
					<div class="p-2 text-xs text-secondary">No matching folders.</div>
				{/if}
			{/if}
		</div>
	{/if}
	<!-- The mounted results supply the folders and integrations even when only filters are visible. -->
	<div class={filterMode === 'only' ? 'hidden' : 'flex flex-col grow min-w-0'}>
		{#if filterMode === 'hidden' && selected?.name}
			{@const label =
				selected.kind === 'owner' ? selected.name.slice(2) : integrationDisplayName(selected.name)}
			<div class="px-2 pt-2 flex">
				<Button
					unifiedSize="sm"
					endIcon={{ icon: X }}
					aria-label={`Clear ${label} filter`}
					wrapperClasses="min-w-0"
					onClick={() => {
						selected = undefined
						selectedByKeyboard = 0
						onFilterPicked?.()
					}}
				>
					<span class="truncate">{label}</span>
				</Button>
			</div>
		{/if}
		<div
			id="flow-editor-flow-atoms"
			data-step-results
			class="min-h-0 overflow-auto grow p-2 gap-1 flex flex-col"
		>
			{#each matches as match, i (match.label)}
				<TopLevelNode
					label={match.label}
					onSelect={match.onSelect}
					chevron={false}
					returnIcon
					selected={selectedByKeyboard === i}
					onHover={() => hover(i)}
				/>
			{/each}

			{#if inlineScripts?.length > 0}
				<div class="flex flex-wrap items-center gap-1">
					<div class="text-2xs font-medium text-secondary ml-2">
						{selectedKind === 'script' ? 'Write code' : `New ${selectedKind} script`}
					</div>
					{#if compactLanguages}
						<Button
							variant="subtle"
							unifiedSize="xs"
							aria-expanded={allLanguages}
							endIcon={{ icon: allLanguages ? ChevronUp : ChevronDown }}
							onClick={() => {
								allLanguages = !allLanguages
								selectedByKeyboard = 0
							}}
						>
							{allLanguages ? 'Show fewer' : 'All languages'}
						</Button>
					{/if}
					{#if actingUser?.is_admin || actingUser?.is_super_admin}
						{#if !openScriptSettings}
							<Button
								onClick={() => (openScriptSettings = true)}
								startIcon={{ icon: SettingsIcon }}
								unifiedSize="xs"
								iconOnly
								variant="subtle"
								title="Edit global default scripts"
							/>
						{:else}
							<Button
								onClick={() => (openScriptSettings = false)}
								startIcon={{ icon: X }}
								variant="accent"
								unifiedSize="xs"
							>
								Close
							</Button>
						{/if}
					{/if}
				</div>
				{#if openScriptSettings}
					<div class="p-2">
						<DefaultScriptsInner small />
					</div>
				{/if}
				{#each inlineScripts as [label, lang], i (lang)}
					<FlowScriptPickerQuick
						eeRestricted={!$enterpriseLicense && enterpriseLangs.includes(lang)}
						selected={selectedByKeyboard === i + inlineOffset}
						onHover={() => hover(i + inlineOffset)}
						{enterpriseLangs}
						{label}
						lang={lang == 'docker' ? 'bash' : lang}
						on:click={() => {
							dispatch('new', {
								kind: selectedKind,
								inlineScript: {
									language: lang == 'docker' ? 'bash' : lang,
									kind: selectedKind,
									subkind:
										lang == 'docker'
											? 'docker'
											: selectedKind == 'preprocessor'
												? 'preprocessor'
												: 'flow',
									summary
								}
							})
						}}
					/>
				{/each}
			{/if}

			{#if (!selected || selected?.kind === 'owner') && (preFilter === 'workspace' || preFilter === 'all')}
				{#if !selected && preFilter === 'all' && filteredWorkspaceItems?.length}
					<div class="pt-2 pb-0 text-2xs font-normal text-secondary ml-2">Workspace</div>
				{/if}
				{#await import('../pickers/WorkspaceScriptPickerQuick.svelte') then Module}
					<Module.default
						bind:owners={
							() => owners,
							(v) => {
								$operatingWorkspace && (cachedOwners[$operatingWorkspace] = v)
								owners = v
							}
						}
						bind:ownerFilter={selected}
						bind:filteredWithOwner={filteredWorkspaceItems}
						filter={funcDesc}
						showEmpty={preFilter !== 'all' || !showHub || selectedKind === 'preprocessor'}
						kind={selectedKind}
						selected={selectedByKeyboard - workspaceOffset}
						on:pickScript
						on:pickFlow
						{displayPath}
						{refreshCount}
						onHover={(i) => hover(workspaceOffset + i)}
					/>
				{/await}
				<div class="pb-1"></div>
			{/if}
			{#if aiSandboxRows.length > 0}
				<div class="pb-0 text-2xs font-normal text-secondary ml-2">{aiSandboxHeading}</div>
				{#each aiSandboxRows as sandbox, i (sandbox.subkind)}
					<FlowScriptPickerQuick
						eeRestricted={false}
						selected={selectedByKeyboard === aiSandboxOffset + i}
						onHover={() => hover(aiSandboxOffset + i)}
						enterpriseLangs={[]}
						label={sandbox.label}
						lang={sandbox.subkind}
						on:click={() => {
							dispatch('new', {
								kind: selectedKind,
								inlineScript: {
									language: 'bun',
									kind: selectedKind,
									subkind: sandbox.subkind,
									summary
								}
							})
						}}
					/>
				{/each}
			{/if}
			{#if showHub && selectedKind != 'preprocessor' && selectedKind != 'flow'}
				{#if (!selected || selected?.kind === 'integrations') && (preFilter === 'hub' || preFilter === 'all')}
					{#if !selected && preFilter !== 'hub'}
						<div class=" pb-0 text-2xs font-normal text-secondary ml-2">Hub</div>
					{/if}
					{#await import('../pickers/PickHubScriptQuick.svelte') then Module}
						<Module.default
							filter={funcDesc}
							bind:apps={
								() => integrations,
								(v) => {
									cachedIntegrations = v
									integrations = v
								}
							}
							appFilter={selected?.name}
							kind={selectedKind}
							selected={selectedByKeyboard - hubOffset}
							on:pickScript
							bind:loading
							{displayPath}
							{refreshCount}
							onHover={(i) => hover(hubOffset + i)}
						/>
					{/await}
				{/if}
			{/if}
		</div>
		{#if showAiActions}
			<GenAiQuick {onGenerate} />
		{/if}
	</div>
</div>
