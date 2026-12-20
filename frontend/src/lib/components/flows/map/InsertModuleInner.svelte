<script lang="ts" module>
	let refreshCount = $state({ val: 0 })
</script>

<script lang="ts">
	import { createEventDispatcher, getContext, onDestroy, onMount, untrack } from 'svelte'
	import StepGenQuick from '$lib/components/copilot/StepGenQuick.svelte'
	import FlowInputsQuick from '../content/FlowInputsQuick.svelte'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import ToggleHubWorkspaceQuick from '$lib/components/ToggleHubWorkspaceQuick.svelte'
	import TopLevelNode, { matchesChoice, type PickerChoice } from '../pickers/TopLevelNode.svelte'
	import RefreshButton from '$lib/components/common/button/RefreshButton.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import { ResourceService } from '$lib/gen'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { useHubPicks } from '$lib/hubPicks'
	import type { FlowEditorContext } from '../types'
	import { logReusableAgentUsage } from '../agentTelemetry'
	import { ArrowLeft, BotIcon, ListFilter, Loader2, Plus } from 'lucide-svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()
	const composeOnlyFlows = $derived($roleCaps.flows === 'compose')
	const hubPicks = useHubPicks()

	const dispatch = createEventDispatcher()
	interface Props {
		stop?: boolean
		funcDesc?: string
		disableAi?: boolean
		kind?: 'script' | 'trigger' | 'preprocessor' | 'failure'
		allowTrigger?: boolean
		toolMode?: boolean
		/** Picking a tool for an agent that is itself a tool, which cannot run agent or decision
		 *  tools: the server drops them from its roster. */
		nestedAgent?: boolean
		/** Narrow layout (450px instead of 650px). Defaults on for the preprocessor
		 *  and failure pickers; set it when the container cannot fit the wide one. */
		small?: boolean
	}

	let {
		stop = false,
		funcDesc: query = $bindable(),
		disableAi = false,
		kind = 'script',
		allowTrigger = true,
		toolMode = false,
		nestedAgent = false,
		small: smallProp = undefined
	}: Props = $props()

	const funcDesc = $derived(query ?? '')
	let customUi: undefined | FlowBuilderWhitelabelCustomUi = getContext('customUi')
	let selectedKind:
		| 'script'
		| 'trigger'
		| 'preprocessor'
		| 'approval'
		| 'flow'
		| 'failure'
		| 'aisandbox'
		| 'aiagent' = $state(untrack(() => kind))
	let preFilter: 'all' | 'workspace' | 'hub' = $state(
		untrack(() => $hubPicks.hub) ? 'all' : 'workspace'
	)
	let loading = $state(false)
	let small = $derived(smallProp ?? (kind === 'preprocessor' || kind === 'failure'))

	// Optional: this picker also renders outside the flow editor's context (the triggers wrapper).
	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	let ws = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)

	// Flagged for the whole menu, whichever pane is showing: the flow builder walks node
	// selection on ArrowUp/ArrowDown while it is unset, which tears the popover down.
	onMount(() => {
		flowEditorContext?.insertButtonOpen.set(true)
	})
	onDestroy(() => {
		flowEditorContext?.insertButtonOpen.set(false)
	})

	let savedAgents = $state<{ path: string; description?: string }[]>([])
	let savedAgentsLoading = $state(false)
	let savedAgentsWs: string | undefined = undefined
	async function loadSavedAgents() {
		const requested = ws
		if (!requested || savedAgentsWs === requested) {
			return
		}
		savedAgentsLoading = true
		try {
			const rs = await ResourceService.listResource({
				workspace: requested,
				resourceType: 'ai_agent',
				perPage: 1000
			})
			if (requested !== ws) return
			savedAgents = rs.map((r) => ({ path: r.path, description: r.description }))
			savedAgentsWs = requested
		} catch {
			savedAgents = []
		} finally {
			savedAgentsLoading = false
		}
	}
	let filteredAgents = $derived(
		funcDesc
			? savedAgents.filter((a) => a.path.toLowerCase().includes(funcDesc.toLowerCase()))
			: savedAgents
	)

	function newBlankAgent() {
		dispatch('close')
		dispatch('new', { kind: 'aiagent' })
	}
	function newLinkedAgent(agentPath: string) {
		dispatch('close')
		logReusableAgentUsage('linked')
		dispatch('new', { kind: 'aiagent', agentPath })
	}
	function newAiSandbox(subkind: 'claudesandbox' | 'pisandbox') {
		dispatch('close')
		dispatch('new', {
			kind: 'script',
			inlineScript: {
				language: 'bun',
				kind: 'script',
				subkind
			}
		})
	}
	const aiSandboxes = [
		{ label: 'Claude Code', subkind: 'claudesandbox' },
		{ label: 'Pi', subkind: 'pisandbox' }
	] as const

	let selectedByKeyboard = $state(0)
	let picker: HTMLDivElement
	let stepGen: StepGenQuick | undefined = $state()
	let currentResult = $state('')

	// Focus stays in search. An async result can replace the highlighted row without
	// changing its index, so announce the current button's name as the list changes.
	function trackResult(list: HTMLDivElement) {
		picker = list
		function update() {
			currentResult = list.querySelector('[data-step-result][aria-current="true"]')?.ariaLabel ?? ''
		}
		const observer = new MutationObserver(update)
		observer.observe(list, {
			childList: true,
			subtree: true,
			attributeFilter: ['aria-current', 'aria-label']
		})
		update()
		return () => observer.disconnect()
	}

	// The rendered list includes asynchronously loaded results. Only the search field owns
	// arrow navigation and Enter. Buttons outside the list (including AI) activate explicitly.
	function navigate(e: KeyboardEvent) {
		if (e.isComposing) return
		if (e.key === 'Escape') {
			dispatch('close')
			return
		}
		if (e.metaKey || e.ctrlKey || e.altKey) return
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Enter') return
		e.preventDefault()
		e.stopPropagation()
		if (filterMode === 'only') {
			filtersOpen = false
			return
		}
		const rows = picker.querySelectorAll<HTMLButtonElement>('[data-step-result]')
		if (e.key === 'Enter') {
			rows[selectedByKeyboard]?.click()
		} else if (rows.length) {
			const delta = e.key === 'ArrowDown' ? 1 : -1
			selectedByKeyboard = (selectedByKeyboard + delta + rows.length) % rows.length
			rows[selectedByKeyboard].scrollIntoView({ block: 'nearest' })
		}
	}

	function selectKind(next?: typeof selectedKind) {
		selectedKind = next ?? 'script'
		selectedByKeyboard = 0
		query = ''
		filtersOpen = false
		browsing = next !== undefined
		if (!next) preFilter = $hubPicks.hub ? 'all' : 'workspace'
		if (next === 'aiagent') loadSavedAgents()
		stepGen?.focus()
	}

	function browse(label: PickerChoice['label'], next: typeof selectedKind): PickerChoice {
		return {
			label,
			selected: selectedKind === next,
			onSelect: () => selectKind(next)
		}
	}

	function insert(label: PickerChoice['label'], kind: string): PickerChoice {
		return {
			label,
			onSelect: () => {
				dispatch('close')
				dispatch('new', { kind })
			}
		}
	}

	function tool(label: PickerChoice['label'], event: string): PickerChoice {
		return {
			label,
			onSelect: () => {
				dispatch(event)
				dispatch('close')
			}
		}
	}

	const groups = $derived.by(() => {
		const actions = [browse('Action', 'script')]
		if (toolMode) {
			actions.push(tool('MCP', 'pickMcpTool'), tool('Web search', 'pickWebsearchTool'))
			// A nested agent cannot park, so the worker drops these tools from its roster.
			if (!nestedAgent) actions.push(tool('Ask a question', 'pickQuestionTool'))
			if (!disableAi) {
				actions.push(tool('AI Agent', 'pickAiAgentTool'))
				if (!nestedAgent) actions.push(tool('AI Decision', 'pickAiDecisionTool'))
			}
			return [{ title: 'Tools', choices: actions }]
		}

		actions.push(browse('Approval/Prompt', 'approval'))
		if (customUi?.flowNode !== false) actions.push(browse('Flow', 'flow'))
		if (customUi?.triggers !== false && allowTrigger) actions.push(browse('Trigger', 'trigger'))
		if (stop) actions.push(browse('End flow', 'script'))

		const logic = [
			insert('Branch to one', 'branchone'),
			insert('Branch to all', 'branchall'),
			insert('For loop', 'forloop'),
			insert('While loop', 'whileloop')
		]
		const ai: PickerChoice[] = []
		if (!disableAi && customUi?.aiAgent !== false) {
			ai.push(browse('AI Agent', 'aiagent'), insert('AI Decision', 'aidecision'))
		}
		if (!disableAi && customUi?.aiSandbox !== false && !composeOnlyFlows) {
			ai.push(browse('AI Sandbox', 'aisandbox'))
		}
		return [
			{ title: 'Actions', choices: actions },
			{ title: 'Logic', choices: logic },
			{ title: 'AI', choices: ai }
		].filter((group) => group.choices.length)
	})

	const choices = $derived(groups.flatMap((group) => group.choices))
	const matches = $derived.by(() => {
		const query = funcDesc.trim().toLowerCase()
		if (query.length < 2 || selectedKind !== 'script' || preFilter !== 'all') return []
		return choices.filter((choice) => !choice.selected && matchesChoice(choice, query))
	})

	const placeholders = {
		script: 'Search steps, scripts and languages',
		trigger: 'Search trigger scripts',
		approval: 'Search approval steps',
		flow: 'Search workspace flows',
		failure: 'Search error handlers',
		preprocessor: 'Search preprocessors',
		aiagent: 'Search saved agents',
		aisandbox: 'Search AI sandboxes'
	}
	const showSources = $derived(
		$hubPicks.hub && ['script', 'trigger', 'failure', 'approval'].includes(selectedKind)
	)
	let width = $state(0)
	let filtersOpen = $state(false)
	let browsing = $state(false)
	const narrow = $derived(width > 0 && width < 420)
	const compact = $derived(narrow || (kind === 'script' && width > 0 && width < 580))
	const stepMenu = $derived(narrow && kind === 'script' && !browsing && !funcDesc)
	const canFilter = $derived(
		compact && !['aiagent', 'aisandbox', 'preprocessor'].includes(selectedKind)
	)
	const iconFilter = $derived(narrow && showSources && width < 310)
	const filtering = $derived(compact && filtersOpen)
	const filterMode = $derived.by(() => {
		if (!compact) return 'inline'
		if (!filtering) return 'hidden'
		return narrow ? 'only' : 'inline'
	})
	const refreshing = $derived(!stepMenu && showSources && preFilter !== 'workspace' && loading)

	let height = $state(0)
	// Tall trigger pickers can fit paths. In a narrow workspace list the path distinguishes
	// items with the same summary when the hover preview has no room.
	const displayPath = $derived.by(
		() => height > 480 || (narrow && (selectedKind === 'flow' || preFilter === 'workspace'))
	)
</script>

<div
	id="flow-editor-insert-module"
	class="flex flex-col h-full gap-2 max-w-full {small ? 'w-[450px]' : 'w-[650px]'}"
	onwheel={(e) => {
		e.stopPropagation()
	}}
	role="none"
	bind:clientHeight={height}
	bind:clientWidth={width}
>
	<div class="flex flex-wrap items-center gap-2">
		{#if narrow && kind === 'script' && !stepMenu}
			<Button
				unifiedSize="sm"
				aria-label="Back to steps"
				title="Back to steps"
				startIcon={{ icon: ArrowLeft }}
				iconOnly
				onClick={() => selectKind()}
			/>
		{/if}
		<StepGenQuick
			bind:this={stepGen}
			bind:funcDesc={
				() => funcDesc,
				(value) => {
					query = value
					selectedByKeyboard = 0
					if (narrow) filtersOpen = false
					picker.querySelector('[data-step-results]')?.scrollTo({ top: 0 })
				}
			}
			placeholder={narrow && !stepMenu && selectedKind === 'script'
				? 'Search steps and scripts'
				: small && selectedKind === 'trigger'
					? 'Search triggers'
					: placeholders[selectedKind]}
			onkeydown={navigate}
			loading={refreshing}
			wide={compact && !narrow}
		/>
		{#if !stepMenu}
			{#if canFilter || showSources}
				<div class={narrow ? 'order-last flex basis-full gap-2 items-center' : 'contents'}>
					{#if canFilter}
						<Button
							unifiedSize="sm"
							startIcon={{ icon: ListFilter }}
							selected={filtering}
							aria-expanded={filtering}
							title={iconFilter ? 'Filters' : undefined}
							iconOnly={iconFilter}
							onClick={() => {
								filtersOpen = !filtersOpen
								browsing = true
							}}
						>
							{#if !iconFilter}
								{filtering && !narrow ? 'Steps' : 'Filters'}
							{/if}
						</Button>
					{/if}
					{#if showSources}
						<ToggleHubWorkspaceQuick
							bind:selected={
								() => preFilter,
								(value) => {
									if (value === preFilter) return
									preFilter = value
									browsing = true
									filtersOpen = !narrow && value !== 'all'
									selectedByKeyboard = 0
									stepGen?.focus()
								}
							}
						/>
					{/if}
				</div>
			{/if}
			<RefreshButton
				size="sm"
				loading={refreshing}
				onClick={() => {
					refreshCount.val += 1
					if (selectedKind === 'aiagent') {
						savedAgentsWs = undefined
						loadSavedAgents()
					}
				}}
			/>
		{/if}
	</div>

	<span role="status" class="sr-only">{filterMode === 'only' ? '' : currentResult}</span>
	<div class="flex flex-row grow min-h-0 gap-2" {@attach trackResult}>
		{#if kind === 'script' && (stepMenu || (!narrow && !filtering))}
			<div class="shrink-0 flex flex-col overflow-auto {stepMenu ? 'w-full gap-1' : 'w-44 gap-2'}">
				{#each groups as group (group.title)}
					<div
						role="group"
						aria-label={group.title}
						class="gap-0.5 {stepMenu ? 'grid grid-cols-2' : 'flex flex-col'}"
					>
						<div
							class="col-span-full text-2xs font-medium text-secondary {stepMenu
								? 'px-2 py-0.5'
								: 'px-3 py-1'}">{group.title}</div
						>
						{#each group.choices as choice (choice.label)}
							{@const index = choices.indexOf(choice)}
							<TopLevelNode
								{...choice}
								grid={stepMenu}
								chevron={choice.selected != null}
								selected={stepMenu ? selectedByKeyboard === index : choice.selected}
								onHover={stepMenu ? () => (selectedByKeyboard = index) : undefined}
							/>
						{/each}
					</div>
				{/each}
			</div>
		{/if}

		{#if selectedKind === 'aiagent'}
			<div data-step-results class="h-full overflow-auto grow min-w-0 p-2 gap-1 flex flex-col">
				<Button
					onClick={newBlankAgent}
					onmousemove={() => (selectedByKeyboard = 0)}
					data-step-result
					aria-current={selectedByKeyboard === 0}
					aria-label="Blank AI agent"
					variant="subtle"
					unifiedSize="sm"
					btnClasses="justify-start {selectedByKeyboard === 0
						? 'bg-surface-hover'
						: 'hover:bg-transparent'}"
				>
					<Plus size={13} class="shrink-0" />
					<span class="grow truncate text-left">Blank AI agent</span>
					{#if selectedByKeyboard === 0}
						<kbd class="!text-xs">&crarr;</kbd>
					{/if}
				</Button>
				{#if savedAgentsLoading}
					<div class="flex items-center gap-2 p-2 text-xs text-tertiary">
						<Loader2 size={13} class="animate-spin" /> Loading saved agents
					</div>
				{:else if filteredAgents.length > 0}
					<div class="pt-2 pb-0 text-2xs font-normal text-secondary ml-2">Saved agents</div>
					{#each filteredAgents as agent, i (agent.path)}
						<Button
							onClick={() => newLinkedAgent(agent.path)}
							onmousemove={() => (selectedByKeyboard = i + 1)}
							data-step-result
							aria-current={selectedByKeyboard === i + 1}
							aria-label={agent.path}
							variant="subtle"
							unifiedSize="sm"
							btnClasses="justify-start {selectedByKeyboard === i + 1
								? 'bg-surface-hover'
								: 'hover:bg-transparent'}"
							title={agent.description || agent.path}
						>
							<BotIcon size={13} class="shrink-0 text-ai" />
							<span class="grow truncate text-left">{agent.path}</span>
							{#if selectedByKeyboard === i + 1}
								<kbd class="!text-xs">&crarr;</kbd>
							{/if}
						</Button>
					{/each}
				{:else}
					<div class="p-2 text-xs text-tertiary">
						{savedAgents.length > 0
							? 'No saved agent matches this search'
							: 'No saved agent in this workspace yet. Configure a blank one, then Save as reusable agent to reuse it.'}
					</div>
				{/if}
			</div>
		{:else if selectedKind === 'aisandbox'}
			<div data-step-results class="h-full overflow-auto grow min-w-0 p-2 gap-1 flex flex-col">
				{#each aiSandboxes.filter((item) => item.label
						.toLowerCase()
						.includes(funcDesc.toLowerCase())) as sandbox, i (sandbox.subkind)}
					<TopLevelNode
						label={sandbox.label}
						chevron={false}
						returnIcon
						selected={selectedByKeyboard === i}
						onSelect={() => newAiSandbox(sandbox.subkind)}
						onHover={() => (selectedByKeyboard = i)}
					/>
				{:else}
					<div class="p-2 text-xs text-tertiary">No matching AI sandboxes.</div>
				{/each}
			</div>
		{:else if !stepMenu}
			{#key [selectedKind, preFilter].join(':')}
				<FlowInputsQuick
					{selectedKind}
					bind:loading
					{disableAi}
					{funcDesc}
					{kind}
					{matches}
					{filterMode}
					onFilterPicked={narrow
						? () => {
								filtersOpen = false
								stepGen?.focus()
							}
						: undefined}
					{toolMode}
					bind:selectedByKeyboard
					on:new
					on:pickScript
					on:pickFlow
					preFilter={selectedKind === 'flow' ? 'workspace' : preFilter}
					{displayPath}
					refreshCount={refreshCount.val}
				/>
			{/key}
		{/if}
	</div>
</div>
