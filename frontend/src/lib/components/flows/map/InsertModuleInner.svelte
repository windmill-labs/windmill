<script lang="ts" module>
	let refreshCount = $state({ val: 0 })
</script>

<script lang="ts">
	import {
		createEventDispatcher,
		getContext,
		onDestroy,
		onMount,
		tick,
		untrack,
		type Snippet
	} from 'svelte'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { slidePage } from '$lib/components/common/modal/PagedContent.svelte'
	import type { HubView, StepSource } from '../pickers/model'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import FlowInputsQuick from '../content/FlowInputsQuick.svelte'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import WorkspaceScriptPickerQuick from '../pickers/WorkspaceScriptPickerQuick.svelte'
	import StepPickerRow from '../pickers/StepPickerRow.svelte'
	import StepPreview from '../pickers/StepPreview.svelte'
	import TopLevelNode from '../pickers/TopLevelNode.svelte'
	import RefreshButton from '$lib/components/common/button/RefreshButton.svelte'
	import { Button } from '$lib/components/common'
	import { ResourceService } from '$lib/gen'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { useHubPicks } from '$lib/hubPicks'
	import { useLocalStorageValue, usePromise } from '$lib/svelte5Utils.svelte'
	import type { FlowEditorContext } from '../types'
	import { logReusableAgentUsage } from '../agentTelemetry'
	import {
		BotIcon,
		ChevronDown,
		ChevronLeft,
		ChevronUp,
		Loader2,
		Plus,
		Search,
		Settings,
		X
	} from 'lucide-svelte'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	// Optional: this picker also renders outside the flow editor's context (the triggers wrapper).
	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	let ws = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)
	const roleCaps = useRoleCapabilities()
	const composeOnlyFlows = $derived($roleCaps.flows === 'compose')
	const hubPicks = useHubPicks()

	const dispatch = createEventDispatcher()
	interface Props {
		stop?: boolean
		funcDesc?: string
		disableAi?: boolean
		kind?: 'script' | 'trigger' | 'preprocessor' | 'failure'
		toolMode?: boolean
		/** Picking a tool for an agent that is itself a tool, which cannot run agent or decision
		 *  tools: the server drops them from its roster. */
		nestedAgent?: boolean
		/** Use the narrower width for embedded pickers. */
		small?: boolean
	}

	let {
		stop = false,
		funcDesc: searchText = $bindable(),
		disableAi = false,
		kind = 'script',
		toolMode = false,
		nestedAgent = false,
		small: smallProp = undefined
	}: Props = $props()

	let customUi: undefined | FlowBuilderWhitelabelCustomUi = getContext('customUi')
	type PageName =
		| 'home'
		| 'hub'
		| 'inline'
		| 'workspace'
		| 'loops'
		| 'branches'
		| 'ai'
		| 'trigger'
		| 'preprocessor'
		| 'approval'
		| 'failure'
		| 'aisandbox'
		| 'aiagent'
	interface Page {
		name: PageName
		tab?: StepSource
		hubView?: HubView
		workspaceFilter?: 'all' | 'script' | 'flow' | 'agent' | 'trigger'
	}
	type Previous = {
		page: Page
		query: string
		selected?: string
		scroll: number
		shortcutScroll?: number
	}
	let page = $state<Page>(untrack(() => ({ name: kind === 'script' ? 'home' : kind })))
	let previous = $state<Previous[]>([])
	const selectedKind = $derived(
		page.name === 'trigger' ||
			page.name === 'preprocessor' ||
			page.name === 'failure' ||
			page.name === 'approval'
			? page.name
			: 'script'
	)
	const hubView = $derived(page.hubView ?? 'home')
	const hubEnabled = $derived($hubPicks.hub && customUi?.hub !== false)
	const hasHub = $derived(hubEnabled && selectedKind !== 'preprocessor')
	const source = $derived.by((): StepSource => {
		if (groupEntries || ['home', 'aiagent', 'aisandbox'].includes(page.name)) return 'quick'
		if (page.name === 'workspace' || page.tab === 'workspace') return 'workspace'
		if ((page.name === 'inline' || page.tab === 'inline') && !composeOnlyFlows) return 'inline'
		if (hasHub) return 'hub'
		return composeOnlyFlows ? 'workspace' : 'inline'
	})
	const includeTriggers = $derived(
		!toolMode && customUi?.triggers !== false && selectedKind === 'script'
	)
	const showFlows = $derived(!toolMode && customUi?.flowNode !== false)
	const showAgents = $derived(!toolMode && customUi?.aiAgent !== false && selectedKind === 'script')
	const workspaceFilter = $derived.by(() => {
		if (selectedKind !== 'script') return selectedKind
		if (!includeTriggers && !showFlows && !showAgents) return 'script'
		if (page.workspaceFilter === 'trigger' && !includeTriggers) return 'all'
		if (page.workspaceFilter === 'flow' && !showFlows) return 'all'
		if (page.workspaceFilter === 'agent' && !showAgents) return 'all'
		return page.workspaceFilter ?? 'all'
	})
	let workspacePicker = $state<WorkspaceScriptPickerQuick>()
	const folder = $derived(workspacePicker?.getBreadcrumb())
	const showSourceTabs = $derived(
		selectedKind !== 'script' && hubView === 'home' && (hasHub || !composeOnlyFlows)
	)
	const atRoot = $derived(page.name === 'home')
	const funcDesc = $derived(searchText ?? '')
	const query = $derived(funcDesc.trim().toLowerCase())
	const atStepHome = $derived(atRoot && !toolMode && !query)
	let restore: Previous | undefined
	let input: TextInput | undefined = $state()
	let picker: HTMLElement | undefined = $state()
	let first = $state<HTMLElement>()
	let highlighted = $state<HTMLElement>()

	const agentList = usePromise(
		async () => {
			if (!ws || !operatingUser.current?.username) return []
			const rows = await ResourceService.listResource({
				workspace: ws,
				resourceType: 'ai_agent',
				perPage: 1000
			})
			return rows.map(({ path, description }) => ({
				kind: 'agent' as const,
				path,
				summary: '',
				description:
					description || 'Use this saved agent’s model, instructions and tools in the flow.'
			}))
		},
		{ loadInit: false }
	)
	$effect(() => {
		;[ws, operatingUser.current?.username, refreshCount.val]
		agentList.clear()
	})
	$effect(() => {
		if (
			showAgents &&
			agentList.status === 'idle' &&
			(page.name === 'aiagent' ||
				(atRoot && query) ||
				(source === 'workspace' && (workspaceFilter === 'all' || workspaceFilter === 'agent')))
		) {
			agentList.refresh()
		}
	})
	const savedAgents = $derived(agentList.value ?? [])
	const workspaceAgents = $derived(
		showAgents
			? {
					items: savedAgents,
					loading: agentList.status === 'loading',
					failed: agentList.status === 'error',
					pick: newLinkedAgent
				}
			: undefined
	)

	let loading = $state(false)
	const loadingResults = $derived(
		loading || ((atRoot || page.name === 'aiagent') && agentList.status === 'loading')
	)
	const active = $derived(
		highlighted ?? (loadingResults && first?.hasAttribute('data-step-trigger') ? undefined : first)
	)
	const canEditDefaults = $derived(
		source === 'inline' &&
			(operatingUser.current?.is_admin || operatingUser.current?.is_super_admin)
	)
	let openScriptSettings = $state(false)
	const showDetails = useLocalStorageValue('flowStep:showDetails', true, 'boolean')
	const detailsLabel = $derived(showDetails.val ? 'Hide step details' : 'Show step details')
	let keyboardExpanded = $state(false)
	const selected = $derived(active?.dataset.stepResult)
	const preview = $derived.by(() => {
		if (atStepHome) return undefined
		if (source === 'workspace') return workspacePicker?.getPreview()
		return active?.dataset.stepNode === 'leaf' ? active.dataset : undefined
	})

	async function toggleDetails() {
		keyboardExpanded = false
		showDetails.val = !showDetails.val
		input?.focus()
		if (showDetails.val) {
			await tick()
			const row =
				source === 'workspace'
					? picker?.querySelector('[data-nav-key][aria-selected="true"]')
					: active
			row?.scrollIntoView({ block: 'nearest' })
		}
	}

	function inspect(target: EventTarget | null) {
		const row = target instanceof Element ? target.closest<HTMLElement>('[data-step-result]') : null
		if (!row || row === highlighted) return
		keyboardExpanded = false
		restore = undefined
		highlighted = row
	}

	// Async sections can load above the highlighted step. Keep Enter on the
	// same button, and fall back to the first result if it disappears.
	function syncSelection() {
		if (!picker) return
		if (highlighted && !picker.contains(highlighted)) highlighted = undefined
		// Triggers also create a loop and schedule. A late trigger result must never
		// take Enter away from an ordinary step in either Workspace or the Hub.
		first =
			(atRoot &&
				query &&
				picker.querySelector<HTMLElement>(
					'[data-step-result]:not([data-step-trigger], [data-step-result^="app/"])'
				)) ||
			picker.querySelector<HTMLElement>('[data-step-result]:not([data-step-trigger])') ||
			picker.querySelector<HTMLElement>('[data-step-result]') ||
			undefined
		if (restore?.selected) {
			const row = picker.querySelector<HTMLElement>(
				`[data-step-result="${CSS.escape(restore.selected)}"]`
			)
			if (row) {
				highlighted = row
				const list = row.closest('[data-step-list]')
				if (list) list.scrollTop = restore.scroll
				if (restore.shortcutScroll) {
					picker.querySelector('[data-step-shortcuts]')?.scrollTo({
						left: restore.shortcutScroll,
						behavior: 'instant'
					})
				}
				restore = undefined
				row.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
			}
		}
	}

	function search(value: string) {
		restore = undefined
		keyboardExpanded = false
		searchText = value
		highlighted = undefined
		picker?.querySelector('[data-step-list]')?.scrollTo(0, 0)
		input?.focus()
	}

	function open(next: Page, filter = '', push = true) {
		if (push)
			previous.push({
				page,
				query: funcDesc,
				selected,
				scroll: picker?.querySelector('[data-step-list]')?.scrollTop ?? 0,
				shortcutScroll: picker?.querySelector('[data-step-shortcuts]')?.scrollLeft
			})
		page = next
		openScriptSettings = false
		loading = false
		search(filter)
		tick().then(syncSelection)
	}

	function back() {
		const last = previous.pop()
		if (!last) return
		open(last.page, last.query, false)
		restore = last
	}

	function openHub(view: HubView) {
		open({ name: atRoot ? 'hub' : page.name, tab: 'hub', hubView: view })
	}

	// Only the search field forwards keys. Focused buttons keep their native activation.
	async function onKeyDown(event: KeyboardEvent) {
		if (event.isComposing || !picker) return
		if (preview && showDetails.val && (event.key === 'PageDown' || event.key === 'PageUp')) {
			event.preventDefault()
			event.stopPropagation()
			keyboardExpanded = event.key === 'PageDown'
			return
		}
		keyboardExpanded = false
		if (source === 'workspace' && event.key !== 'Tab') {
			workspacePicker?.handleKeydown(event)
			if (event.defaultPrevented) return
		}
		if (event.key === 'Escape') {
			dispatch('close')
			return
		}
		if (!funcDesc && previous.length && (event.key === 'ArrowLeft' || event.key === 'Backspace')) {
			event.preventDefault()
			event.stopPropagation()
			back()
			return
		}
		const shortcuts = active?.closest('[data-step-shortcuts]')
		if (active && shortcuts && (event.key === 'ArrowLeft' || event.key === 'ArrowRight')) {
			event.preventDefault()
			event.stopPropagation()
			const cards = Array.from(shortcuts.querySelectorAll<HTMLElement>('[data-step-result]'))
			const card = cards[cards.indexOf(active) + (event.key === 'ArrowRight' ? 1 : -1)]
			if (card) {
				inspect(card)
				card.scrollIntoView({ block: 'nearest', inline: 'nearest', behavior: 'instant' })
			}
			return
		}
		if (!funcDesc && event.key === 'ArrowRight' && active?.dataset.stepNode === 'page') {
			event.preventDefault()
			event.stopPropagation()
			active.click()
			return
		}
		if (!['ArrowDown', 'ArrowUp', 'Enter'].includes(event.key)) return

		event.preventDefault()
		event.stopPropagation()
		if (event.key === 'Enter') {
			active?.click()
			return
		}
		const rows = Array.from(picker.querySelectorAll<HTMLElement>('[data-step-result]'))
		const strip = picker.querySelector<HTMLElement>('[data-step-shortcuts]')
		if (strip) {
			const cards = strip.querySelectorAll<HTMLElement>('[data-step-result]')
			const entry = shortcuts && active ? active : cards[Number(strip.dataset.stepShortcuts)]
			rows.splice(0, cards.length, entry)
		}
		if (!rows.length) return
		const index = active ? rows.indexOf(active) : event.key === 'ArrowDown' ? -1 : 0
		const row = rows[(index + (event.key === 'ArrowDown' ? 1 : -1) + rows.length) % rows.length]
		inspect(row)
		await tick()
		row.scrollIntoView({ block: 'nearest' })
	}

	let small = $derived(smallProp ?? (kind === 'preprocessor' || kind === 'failure'))

	// Flagged for the whole menu, whichever pane is showing: the flow builder walks node
	// selection on ArrowUp/ArrowDown while it is unset, which tears the popover down.
	onMount(() => {
		input?.focus()
		flowEditorContext?.insertButtonOpen.set(true)
		syncSelection()
		const observer = new MutationObserver(syncSelection)
		if (picker) observer.observe(picker, { childList: true, subtree: true })
		return () => observer.disconnect()
	})
	onDestroy(() => {
		flowEditorContext?.insertButtonOpen.set(false)
	})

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

	const filteredSandboxes = $derived(
		aiSandboxes.filter(({ label }) => label.toLowerCase().includes(funcDesc.toLowerCase()))
	)

	type Entry = { label: string; hint?: string } & (
		| { page: PageName }
		| { insert: 'forloop' | 'whileloop' | 'branchone' | 'branchall' | 'aidecision' }
		| {
				tool:
					| 'pickMcpTool'
					| 'pickWebsearchTool'
					| 'pickQuestionTool'
					| 'pickAiAgentTool'
					| 'pickAiDecisionTool'
		  }
	)
	const loopEntries: Entry[] = [
		{ label: 'For loop', insert: 'forloop' },
		{ label: 'While loop', insert: 'whileloop' }
	]
	const branchEntries: Entry[] = [
		{ label: 'Branch to one', insert: 'branchone' },
		{ label: 'Branch to all', insert: 'branchall' }
	]
	const sandboxEntry = $derived<Entry | undefined>(
		customUi?.aiSandbox !== false && !composeOnlyFlows
			? { label: 'AI Sandbox', page: 'aisandbox' }
			: undefined
	)
	const aiEntries = $derived.by(() => {
		const entries: Entry[] = []
		if (customUi?.aiAgent !== false) {
			entries.push(
				{ label: 'AI Agent', page: 'aiagent' },
				{ label: 'AI Decision', insert: 'aidecision' }
			)
		}
		if (sandboxEntry) entries.push(sandboxEntry)
		return entries
	})
	const decisionEntry = $derived(
		aiEntries.find((entry) => 'insert' in entry && entry.insert === 'aidecision')
	)
	const groupEntries = $derived.by(() => {
		if (page.name === 'loops') return loopEntries
		if (page.name === 'branches')
			return decisionEntry ? [...branchEntries, decisionEntry] : branchEntries
		if (page.name === 'ai') return aiEntries
	})
	const homeSections = $derived.by(() => {
		const actions: Entry[] = []
		if (hubEnabled) actions.push({ label: 'Integrations', page: 'hub' })
		actions.push({
			label: 'Workspace',
			hint: ['Scripts', showFlows && 'flows', showAgents && 'AI agents'].filter(Boolean).join(', '),
			page: 'workspace'
		})
		if (!composeOnlyFlows) actions.push({ label: 'New script', page: 'inline' })
		const entries: Entry[] = []
		if (toolMode) {
			entries.push(
				{ label: 'MCP', tool: 'pickMcpTool' },
				{ label: 'Web search', tool: 'pickWebsearchTool' }
			)
			if (!nestedAgent) entries.push({ label: 'Ask a question', tool: 'pickQuestionTool' })
			entries.push({ label: 'AI Agent', tool: 'pickAiAgentTool' })
			if (!nestedAgent) entries.push({ label: 'AI Decision', tool: 'pickAiDecisionTool' })
			if (!query && sandboxEntry) entries.push(sandboxEntry)
		} else {
			entries.push(
				{ label: 'Loops', hint: 'For each or while', page: 'loops' },
				{
					label: 'Branches',
					hint: decisionEntry ? 'One, all or AI decision' : 'Run one or all',
					page: 'branches'
				},
				{ label: 'Ask for approval', hint: 'Or collect input', page: 'approval' }
			)
			if (aiEntries.length)
				entries.push({
					label: 'AI',
					hint:
						customUi?.aiAgent === false
							? 'Sandboxes'
							: aiEntries.length === 2
								? 'Agents and decisions'
								: 'Agents, decisions, sandboxes',
					page: 'ai'
				})
			if (stop) entries.push({ label: 'End flow', page: 'home' })
		}
		return [
			{ label: 'Actions', items: actions },
			{ label: toolMode ? 'Tools' : 'Flow control', items: entries }
		]
	})
	const entries = $derived.by(() => {
		const items = groupEntries ?? homeSections.flatMap((section) => section.items)
		if (!query) return items
		if (atRoot && !toolMode) {
			if (includeTriggers)
				items.push({ label: 'Triggers', hint: 'Poll for new items', page: 'trigger' })
			items.push(...loopEntries, ...branchEntries, ...aiEntries)
		}
		return items.filter((item) => {
			if ('page' in item && item.page === 'approval') {
				return [
					item.label.toLowerCase(),
					'approvals',
					'approve',
					'prompt',
					'input',
					'request approval'
				].some((term) => term.startsWith(query))
			}
			return (
				item.label.toLowerCase().includes(query) ||
				('page' in item && item.page === 'inline' && 'inline script'.startsWith(query)) ||
				('page' in item &&
					item.page === 'workspace' &&
					('scripts'.startsWith(query) || (showFlows && 'flows'.startsWith(query)))) ||
				('page' in item &&
					item.page === 'hub' &&
					['hub', 'prebuilt steps', 'steps', 'actions'].some((word) => word.startsWith(query)))
			)
		})
	})

	function choose(entry: Entry) {
		if ('page' in entry) open({ name: entry.page })
		else if ('tool' in entry) {
			dispatch(entry.tool)
			dispatch('close')
		} else {
			dispatch('close')
			dispatch('new', { kind: entry.insert })
		}
	}

	const title = $derived.by(() => {
		if (typeof hubView === 'object') return integrationDisplayName(hubView.app)
		if (hubView === 'integrations' || page.name === 'hub') return 'Integrations'
		switch (page.name) {
			case 'inline':
				return 'New script'
			case 'workspace':
				return 'Workspace'
			case 'loops':
				return 'Loops'
			case 'branches':
				return 'Branches'
			case 'ai':
				return 'AI'
			case 'aiagent':
				return 'AI Agent'
			case 'aisandbox':
				return 'AI Sandbox'
			case 'approval':
				return 'Ask for approval'
			case 'trigger':
				return 'Triggers'
			case 'failure':
				return 'Error handler'
			case 'preprocessor':
				return 'Preprocessor'
			default:
				return ''
		}
	})
	const breadcrumb = $derived(folder ? `${title} › ${folder.label}` : title)

	const placeholder = $derived.by(() => {
		if (atRoot) {
			if (toolMode) return 'Search tools and scripts'
			return hubEnabled ? 'Search steps, scripts and integrations' : 'Search steps and scripts'
		}
		if (hubView === 'integrations') return 'Search integrations'
		if (typeof hubView === 'object')
			return `Search ${title} ${selectedKind === 'trigger' ? 'triggers' : 'steps'}`
		if (page.name === 'loops' || page.name === 'branches') return `Search ${page.name}`
		if (page.name === 'ai') return 'Search AI steps'
		if (page.name === 'aiagent') return 'Search saved agents'
		if (page.name === 'aisandbox') return 'Search AI sandboxes'
		if (source === 'workspace') {
			if (workspaceFilter === 'trigger') return 'Search workspace triggers'
			if (workspaceFilter === 'approval') return 'Search workspace approval scripts'
			if (workspaceFilter === 'agent') return 'Search saved agents'
			if (workspaceFilter === 'all') return 'Search workspace steps by name or path'
			return workspaceFilter === 'flow' ? 'Search workspace flows' : 'Search workspace scripts'
		}
		if (source === 'inline') return 'Search languages'
		if (page.name === 'approval') return 'Search approval steps'
		if (page.name === 'trigger') return 'Search triggers and integrations'
		return 'Search integrations and steps'
	})
</script>

{#snippet navigation(hints: Partial<Record<PageName, Snippet | string>> = {})}
	{#snippet rows(items: Entry[])}
		{#each items as entry (entry.label)}
			<TopLevelNode
				label={entry.label}
				hint={('page' in entry && hints[entry.page]) || entry.hint}
				chevron={'page' in entry}
				selected={selected === entry.label}
				onSelect={() => choose(entry)}
			/>
		{:else}
			{#if !atRoot}
				<div class="text-xs text-secondary py-3 px-2" role="status">No matching steps.</div>
			{/if}
		{/each}
	{/snippet}
	{#if atStepHome}
		{#each homeSections as section, i (section.label)}
			<div
				role="group"
				aria-label={section.label}
				class="flex shrink-0 flex-col gap-1 [@media(max-height:544px)]:gap-0"
			>
				<span
					class="px-3 pb-1 text-xs font-normal leading-tight text-hint {i === 0
						? 'pt-1'
						: 'pt-3'} [@media(max-height:544px)]:py-0"
					aria-hidden="true">{section.label}</span
				>
				{@render rows(section.items)}
			</div>
		{/each}
	{:else}
		{@render rows(entries)}
	{/if}
{/snippet}

<div
	bind:this={picker}
	id="flow-editor-insert-module"
	data-step-home={atStepHome || undefined}
	class="flex flex-col h-full min-h-0 gap-1 max-w-full overflow-clip [overflow-clip-margin:8px] [&_[role=option]]:duration-0 [&_[role=presentation]]:duration-0 {atStepHome
		? '[@media(max-height:544px)]:[&_[data-step-result]]:h-7 [@media(max-height:544px)]:[&_[data-step-list]]:py-0'
		: ''} {small ? 'w-[420px]' : 'w-[460px]'}"
	onwheel={(e) => {
		e.stopPropagation()
	}}
	onmousemove={(event) => inspect(event.target)}
	onfocusin={(event) => inspect(event.target)}
	role="none"
>
	<div class="relative flex items-center shrink-0">
		<Search size={16} class="absolute left-2 text-secondary pointer-events-none" />
		<TextInput
			bind:this={input}
			value={funcDesc}
			class="pl-8 {funcDesc ? 'pr-16' : 'pr-9'}"
			size="md"
			inputProps={{
				placeholder,
				'aria-label': placeholder,
				type: 'text',
				oninput: (e) => search(e.currentTarget.value),
				onkeydown: onKeyDown
			}}
		/>
		<div class="absolute right-0.5 flex items-center">
			{#if funcDesc}
				<Button
					variant="subtle"
					unifiedSize="sm"
					iconOnly
					startIcon={{ icon: X }}
					title="Clear search"
					aria-label="Clear search"
					onClick={() => search('')}
				/>
			{/if}
			{#if canEditDefaults}
				{@const label = openScriptSettings
					? 'Close script settings'
					: 'Edit global default scripts'}
				<Button
					variant="subtle"
					unifiedSize="sm"
					iconOnly
					startIcon={{ icon: openScriptSettings ? X : Settings }}
					title={label}
					aria-label={label}
					aria-expanded={openScriptSettings}
					onClick={() => {
						openScriptSettings = !openScriptSettings
						if (openScriptSettings) picker?.querySelector('[data-step-list]')?.scrollTo(0, 0)
					}}
				/>
			{:else if source === 'hub' || source === 'workspace' || page.name === 'aiagent' || (atRoot && query)}
				<RefreshButton
					size="sm"
					loading={loadingResults}
					onClick={() => {
						restore = undefined
						highlighted = undefined
						refreshCount.val += 1
					}}
				/>
			{/if}
		</div>
	</div>
	{#if previous.length || folder || showSourceTabs}
		<div class="flex h-6 shrink-0 items-center justify-between gap-1">
			{#if previous.length || folder}
				<Button
					data-step-back
					variant="subtle"
					unifiedSize="sm"
					wrapperClasses="min-w-0 flex-1"
					btnClasses="h-6 justify-start min-w-0 gap-1 px-1"
					startIcon={{ icon: ChevronLeft }}
					onClick={() => {
						if (folder) {
							folder.goUp()
							input?.focus()
						} else back()
					}}
					title={breadcrumb}
					aria-label={`Back from ${folder?.label ?? title}`}
				>
					<span class="truncate text-left" dir={folder ? 'rtl' : 'ltr'}>
						<span dir="ltr">{breadcrumb}</span>
					</span>
				</Button>
			{:else}
				<span class="truncate px-1 text-xs font-medium">{title}</span>
			{/if}
			{#if page.name === 'workspace' && (showFlows || showAgents || includeTriggers)}
				<ToggleButtonGroup
					class="h-full shrink-0 [&_button]:h-full"
					noWFull
					selected={workspaceFilter}
					onSelected={(value) => {
						page.workspaceFilter = value
						input?.focus()
					}}
				>
					{#snippet children({ item })}
						<ToggleButton size="xs" value="all" label="All" {item} />
						<ToggleButton size="xs" value="script" label="Scripts" {item} />
						{#if showFlows}
							<ToggleButton size="xs" value="flow" label="Flows" {item} />
						{/if}
						{#if showAgents}
							<ToggleButton size="xs" value="agent" label="Agents" {item} />
						{/if}
						{#if includeTriggers}
							<ToggleButton size="xs" value="trigger" label="Triggers" {item} />
						{/if}
					{/snippet}
				</ToggleButtonGroup>
			{:else if showSourceTabs}
				<ToggleButtonGroup
					class="h-full shrink-0 [&_button]:h-full"
					noWFull
					selected={source}
					onSelected={(tab) => open({ name: page.name, tab }, '', false)}
				>
					{#snippet children({ item })}
						{#if hasHub}
							<ToggleButton size="xs" value="hub" label="Integrations" {item} />
						{/if}
						<ToggleButton size="xs" value="workspace" label="Workspace" {item} />
						{#if !composeOnlyFlows}
							<ToggleButton size="xs" value="inline" label="New script" {item} />
						{/if}
					{/snippet}
				</ToggleButtonGroup>
			{/if}
		</div>
	{/if}

	<div
		use:slidePage={previous.length + (folder?.depth ?? 0)}
		class="group/steps flex flex-col grow min-h-0"
	>
		{#if !atStepHome}
			<!-- Reserve space on mixed pages so previewing the last visible step can't cover it.
			     Keep the toggle reachable by Tab before the results. -->
			<div
				class="relative order-last mx-0.5 shrink-0 hidden group-has-[[data-step-node=leaf]]/steps:flex justify-end {showDetails.val
					? 'mt-1 h-20'
					: 'h-7'}"
			>
				{#if preview}
					{#if showDetails.val}
						{#key refreshCount.val}
							<StepPreview
								{keyboardExpanded}
								data={preview}
								onRestore={(key) => {
									if (source === 'workspace') workspacePicker?.highlight(key)
									else
										inspect(
											picker?.querySelector(`[data-step-result="${CSS.escape(key)}"]`) ?? null
										)
								}}
								workspace={ws ?? ''}
								hubCode={customUi?.hubCode !== false && $roleCaps.code}
							/>
						{/key}
					{/if}
					<Button
						variant="subtle"
						unifiedSize="sm"
						iconOnly={showDetails.val}
						endIcon={{ icon: showDetails.val ? ChevronDown : ChevronUp, props: { size: 14 } }}
						wrapperClasses={showDetails.val ? 'absolute bottom-0 right-0 z-20' : ''}
						btnClasses="gap-1 pr-2 font-normal text-tertiary"
						title={showDetails.val ? detailsLabel : undefined}
						aria-label={detailsLabel}
						aria-expanded={showDetails.val}
						onClick={toggleDetails}
					>
						{detailsLabel}
					</Button>
				{/if}
			</div>
		{/if}
		{#if source === 'workspace'}
			{#key ws}
				<WorkspaceScriptPickerQuick
					bind:this={workspacePicker}
					workspace={ws ?? ''}
					kind={workspaceFilter}
					{includeTriggers}
					{showFlows}
					{workspaceAgents}
					filter={funcDesc}
					refreshCount={refreshCount.val}
					bind:loading
					on:pickScript
					on:pickFlow
				/>
			{/key}
		{:else if groupEntries}
			<div
				data-step-list
				class="min-h-0 overflow-auto grow min-w-0 py-1 px-0.5 gap-1 flex flex-col"
			>
				{@render navigation()}
			</div>
		{:else if page.name === 'aiagent'}
			<div
				data-step-list
				class="min-h-0 overflow-auto grow min-w-0 py-1 px-0.5 gap-1 flex flex-col"
			>
				<StepPickerRow
					value="blank"
					label="Blank AI agent"
					description="Choose a model, write instructions and give the agent tools it can use to complete a task."
					selected={selected === 'blank'}
					icon={{ icon: Plus }}
					onSelect={newBlankAgent}
				/>
				{#if agentList.status === 'loading'}
					<div class="flex items-center gap-2 p-2 text-xs text-tertiary">
						<Loader2 size={13} class="animate-spin" /> Loading saved agents
					</div>
				{:else if agentList.status === 'error'}
					<div class="p-2 text-xs text-tertiary" role="status">
						Couldn’t load saved agents. Refresh to try again.
					</div>
				{:else if filteredAgents.length > 0}
					<div class="h-6 shrink-0 px-3 flex items-center text-xs font-medium text-secondary"
						>Saved agents</div
					>
					{#each filteredAgents as agent (agent.path)}
						<StepPickerRow
							label={agent.path}
							selected={selected === agent.path}
							onSelect={() => newLinkedAgent(agent.path)}
							icon={{ icon: BotIcon, classes: 'text-ai' }}
							description={agent.description}
						/>
					{/each}
				{:else}
					<div class="p-2 text-xs text-tertiary">
						{savedAgents.length > 0
							? 'No saved agent matches this search'
							: 'No saved agent in this workspace yet. Configure a blank one, then Save as reusable agent to reuse it.'}
					</div>
				{/if}
			</div>
		{:else if page.name === 'aisandbox'}
			<div
				data-step-list
				class="min-h-0 overflow-auto grow min-w-0 py-1 px-0.5 gap-1 flex flex-col"
			>
				{#each filteredSandboxes as sandbox (sandbox.subkind)}
					<TopLevelNode
						label={sandbox.label}
						selected={selected === sandbox.label}
						onSelect={() => newAiSandbox(sandbox.subkind)}
					/>
				{:else}
					<div class="p-2 text-xs text-secondary">No matching AI sandboxes.</div>
				{/each}
			</div>
		{:else}
			<div class="flex flex-col grow min-h-0 min-w-0">
				{#key `${selectedKind}-${source}`}
					<FlowInputsQuick
						{selectedKind}
						{source}
						{disableAi}
						navigation={entries.length ? navigation : undefined}
						onHighlight={(row) => {
							inspect(row)
							input?.focus()
						}}
						{hasHub}
						{includeTriggers}
						{openHub}
						showWorkspace={() => open({ name: 'workspace' }, funcDesc)}
						{funcDesc}
						workspace={ws ?? ''}
						{showFlows}
						{workspaceAgents}
						{hubView}
						{selected}
						bind:loading
						on:new
						on:pickScript
						on:pickFlow
						openScriptSettings={canEditDefaults && openScriptSettings}
						refreshCount={refreshCount.val}
					/>
				{/key}
			</div>
		{/if}
	</div>
</div>
