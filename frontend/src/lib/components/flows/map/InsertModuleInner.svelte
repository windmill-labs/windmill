<script lang="ts" module>
	import { aiSandboxes, type AiSandbox } from '$lib/components/aiSandboxes'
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
		type ComponentProps,
		type Snippet
	} from 'svelte'
	import { SvelteSet } from 'svelte/reactivity'
	import { integrationDisplayName } from '$lib/components/resourceTypeDisplay'
	import { overlayStack } from '$lib/components/common/overlayHost.svelte'
	import { randomUUID } from '$lib/utils/uuid'
	import { slidePage } from '$lib/components/common/modal/PagedContent.svelte'
	import type { StepSource } from '../pickers/model'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import FlowInputsQuick from '../content/FlowInputsQuick.svelte'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'
	import WorkspaceScriptPickerQuick from '../pickers/WorkspaceScriptPickerQuick.svelte'
	import StepPickerRow from '../pickers/StepPickerRow.svelte'
	import StepPickerSkeleton from '../pickers/StepPickerSkeleton.svelte'
	import StepPreview from '../pickers/StepPreview.svelte'
	import TopLevelNode from '../pickers/TopLevelNode.svelte'
	import RefreshButton from '$lib/components/common/button/RefreshButton.svelte'
	import { Button } from '$lib/components/common'
	import { ResourceService } from '$lib/gen'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { useHubPicks } from '$lib/hubPicks'
	import { loadHubFlows } from '$lib/hub'
	import RunnableIcon from '$lib/components/RunnableIcon.svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import type { FlowEditorContext } from '../types'
	import { logReusableAgentUsage } from '../agentTelemetry'
	import { BotIcon, ChevronLeft, Plus, Search, Settings, X } from 'lucide-svelte'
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
	const hubPicks = useHubPicks()

	const dispatch = createEventDispatcher()
	interface Props {
		stop?: boolean
		funcDesc?: string
		disableAi?: boolean
		kind?: 'script' | 'trigger' | 'preprocessor' | 'failure'
		toolMode?: boolean
		appMode?: boolean
		/** Draws a flow in the details panel. Passed in because the graph itself imports this picker. */
		flowGraph?: ComponentProps<typeof StepPreview>['flowGraph']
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
		appMode = false,
		flowGraph,
		nestedAgent = false,
		small: smallProp = undefined
	}: Props = $props()

	const canAuthor = $derived(appMode ? $roleCaps.apps === 'full' : $roleCaps.flows !== 'compose')
	let customUi: undefined | FlowBuilderWhitelabelCustomUi = getContext('customUi')
	type PageName =
		| 'home'
		| 'hub'
		| 'hubflows'
		| 'inline'
		| 'workspace'
		| 'trigger'
		| 'preprocessor'
		| 'approval'
		| 'failure'
		| 'aiagent'
	interface Page {
		name: PageName
		tab?: StepSource
		app?: string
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
	const hubEnabled = $derived($hubPicks.hub && customUi?.hub !== false)
	const hasHub = $derived(hubEnabled && selectedKind !== 'preprocessor')
	const source = $derived.by((): StepSource => {
		if (page.name === 'home' || page.name === 'aiagent') return 'quick'
		if (page.name === 'approval' && !page.tab && (hasHub || canAuthor)) return 'quick'
		if (page.name === 'workspace' || page.tab === 'workspace') return 'workspace'
		if ((page.name === 'inline' || page.tab === 'inline') && canAuthor) return 'inline'
		if (hasHub) return 'hub'
		return canAuthor ? 'inline' : 'workspace'
	})
	const browseSteps = $derived(!appMode && !toolMode && selectedKind === 'script')
	const includeTriggers = $derived(browseSteps && customUi?.triggers !== false)
	const includeFailures = $derived(
		browseSteps && !!flowEditorContext && !flowEditorContext.flowStore.val.value.failure_module
	)
	const showFlows = $derived(!toolMode && customUi?.flowNode !== false)
	const showHubFlows = $derived(appMode && hubEnabled && $roleCaps.code && showFlows)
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
		selectedKind !== 'script' && selectedKind !== 'approval' && !page.app && (hasHub || canAuthor)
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
				description: description || 'Use this saved agent’s model, instructions and tools.'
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

	const browsingHubFlows = $derived(page.name === 'hubflows')
	const includeHubFlows = $derived(
		showHubFlows &&
			(browsingHubFlows || (atRoot && !!query) || (page.name === 'hub' && !!(page.app || query)))
	)
	const hubFlows = usePromise(loadHubFlows, { loadInit: false })
	$effect(() => {
		;[ws, refreshCount.val]
		hubFlows.clear()
	})
	$effect(() => {
		if (includeHubFlows && hubFlows.status === 'idle') hubFlows.refresh()
	})
	const hubFlowLimit = 2
	const matchingFlows = $derived(
		(hubFlows.value ?? []).filter(
			({ summary, apps }) =>
				(!page.app || apps.includes(page.app)) &&
				(!query ||
					summary.toLowerCase().includes(query) ||
					apps.some(
						(app) =>
							app.includes(query) || integrationDisplayName(app).toLowerCase().includes(query)
					))
		)
	)

	let loading = $state(false)
	const loadingResults = $derived(
		loading ||
			(includeHubFlows && hubFlows.status === 'loading') ||
			((atRoot || page.name === 'aiagent') && agentList.status === 'loading')
	)
	const active = $derived(
		highlighted ??
			(loadingResults && first?.hasAttribute('data-step-secondary') ? undefined : first)
	)
	const canEditDefaults = $derived(
		source === 'inline' &&
			(operatingUser.current?.is_admin || operatingUser.current?.is_super_admin)
	)
	let openScriptSettings = $state(false)
	let stepPreview = $state<StepPreview>()
	const selected = $derived(active?.dataset.stepResult)
	const preview = $derived.by(() => {
		// Top-level rows explain themselves with a hint. The items of a group have none.
		if (atStepHome && !active?.closest('[data-step-group]')) return
		if (source === 'workspace') return workspacePicker?.getPreview()
		if (active?.dataset.stepNode === 'leaf') return { data: active.dataset, row: active }
	})

	function inspect(target: EventTarget | null) {
		const row = target instanceof Element ? target.closest<HTMLElement>('[data-step-result]') : null
		if (!row || row === highlighted) return
		restore = undefined
		highlighted = row
	}

	const words = (text: string) =>
		text
			.toLowerCase()
			.split(/[^\p{L}\p{N}]+/u)
			.filter(Boolean)

	// A query naming an integration exactly already lists that integration's own steps, so
	// only a partial name ("teams" for Microsoft Teams) sends Enter to the integration row.
	function integrationByWord(root: HTMLElement) {
		const rows = Array.from(root.querySelectorAll<HTMLElement>('[data-step-result^="app/"]'))
		const queryWords = words(query)
		if (!queryWords.length) return
		const named = (row: HTMLElement) =>
			row.dataset.stepTitle?.toLowerCase() === query ||
			row.dataset.stepResult?.slice('app/'.length).toLowerCase() === query
		if (rows.some(named)) return
		const matches = rows.filter((row) => {
			const title = words(row.dataset.stepTitle ?? '')
			return title.some((_, i) => queryWords.every((word, j) => title[i + j] === word))
		})
		return matches.length === 1 ? matches[0] : undefined
	}

	// Async sections can load above the highlighted step. Keep Enter on the
	// same button, and fall back to the first result if it disappears.
	function syncSelection() {
		if (!picker) return
		if (highlighted && !picker.contains(highlighted)) highlighted = undefined
		// Late results that change the flow structure must not take Enter away from an ordinary step.
		const step =
			atRoot && query
				? picker.querySelector<HTMLElement>(
						'[data-step-result]:not([data-step-secondary], [data-step-result^="app/"])'
					)
				: null
		// An integration row may only displace a Hub step: a language ("ansible"), an AI sandbox
		// ("code") or a workspace item ("chat") keeps Enter even when an integration's name has the word.
		const app =
			atRoot && query && (!step || step.dataset.stepResult?.startsWith('hub/'))
				? integrationByWord(picker)
				: undefined
		first =
			app ||
			step ||
			picker.querySelector<HTMLElement>('[data-step-result]:not([data-step-secondary])') ||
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

	function openIntegration(app: string) {
		open({ name: atRoot ? 'hub' : page.name, tab: 'hub', app })
	}

	// A modal handles Escape in capture, before the picker can stop it.
	// Scheduled Poll already owns a stack entry through its Disposable.
	const overlays = overlayStack()
	const inPopover = $derived(kind !== 'trigger')
	onMount(() => {
		if (!inPopover) return
		const id = randomUUID()
		overlays.val.push(id)
		return () => {
			overlays.val = overlays.val.filter((entry) => entry !== id)
		}
	})

	function dismissOnEscape(event: KeyboardEvent) {
		if (event.key !== 'Escape' || event.isComposing || event.defaultPrevented) return
		if (stepPreview?.handleKeydown(event) || !inPopover) return
		event.preventDefault()
		event.stopPropagation()
		dispatch('close')
	}

	// Only the search field forwards navigation keys. Focused buttons keep their native activation.
	async function onKeyDown(event: KeyboardEvent) {
		if (event.isComposing || !picker || event.key === 'Escape') return
		if (stepPreview?.handleKeydown(event)) return
		if (source === 'workspace' && event.key !== 'Tab') {
			workspacePicker?.handleKeydown(event)
			if (event.defaultPrevented) return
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
		const group = active?.closest<HTMLElement>('[data-step-group]')?.dataset.stepGroup
		if (!funcDesc && event.key === 'ArrowLeft' && group && expandedGroups.has(group)) {
			event.preventDefault()
			event.stopPropagation()
			toggleGroup(group)
			return
		}
		if (
			!funcDesc &&
			event.key === 'ArrowRight' &&
			(active?.dataset.stepNode === 'page' ||
				(active?.dataset.stepNode === 'group' && group && !expandedGroups.has(group)))
		) {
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
		if (appMode) return dispatch('pickAgent', { path: agentPath })
		dispatch('close')
		logReusableAgentUsage('linked')
		dispatch('new', { kind: 'aiagent', agentPath })
	}
	function newAiSandbox(subkind: AiSandbox) {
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

	type Entry = { label: string; hint?: string } & (
		| { page: PageName }
		| { items: Entry[] }
		| { sandbox: AiSandbox }
		| { insert: 'forloop' | 'whileloop' | 'branchone' | 'branchall' | 'trycatch' | 'aidecision' }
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
		customUi?.aiSandbox !== false && canAuthor
			? {
					label: 'AI Sandbox',
					hint: aiSandboxes.map((s) => s.label).join(', '),
					items: aiSandboxes.map(({ label, subkind }) => ({ label, sandbox: subkind }))
				}
			: undefined
	)
	const decisionEntry = $derived<Entry | undefined>(
		customUi?.aiAgent !== false ? { label: 'AI Decision', insert: 'aidecision' } : undefined
	)
	const expandedGroups = new SvelteSet<string>()
	async function toggleGroup(label: string) {
		const row = Array.from(
			picker?.querySelectorAll<HTMLElement>('[data-step-node="group"]') ?? []
		).find((row) => row.dataset.stepResult === label)
		if (row) inspect(row)
		const expand = !expandedGroups.has(label)
		if (expand) expandedGroups.add(label)
		else expandedGroups.delete(label)
		// Arrow keys only work from the search field, and a click moved focus to the row.
		input?.focus()
		if (!expand) return
		await tick()
		row
			?.closest('[data-step-group]')
			?.querySelector('[role=group]')
			?.scrollIntoView({ block: 'nearest' })
	}
	const homeSections = $derived.by(() => {
		const actions: Entry[] = []
		if (canAuthor) actions.push({ label: 'New script', page: 'inline' })
		actions.push({
			label: 'Workspace',
			hint: ['Scripts', showFlows && 'flows', showAgents && 'AI agents'].filter(Boolean).join(', '),
			page: 'workspace'
		})
		if (hubEnabled) actions.push({ label: 'Integrations', page: 'hub' })
		if (showHubFlows)
			actions.push({ label: 'Hub flows', page: 'hubflows', hint: 'Search by name or integration' })
		if (appMode) return [{ label: 'Add to backend', items: actions }]
		if (!toolMode) {
			if (customUi?.aiAgent !== false)
				actions.push({ label: 'AI Agent', hint: 'Blank or saved', page: 'aiagent' })
			// A search lists the sandboxes in their own section of the results.
			if (!query && sandboxEntry) actions.push(sandboxEntry)
		}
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
				{
					label: 'Branches',
					hint: decisionEntry ? 'One, all or AI decision' : 'Run one or all',
					items: decisionEntry ? [...branchEntries, decisionEntry] : branchEntries
				},
				{ label: 'Loops', hint: 'For each or while', items: loopEntries },
				{
					label: 'Suspend & approval',
					hint: 'Resumed by a person or an API call',
					page: 'approval'
				}
			)
			if (stop) entries.push({ label: 'End flow', page: 'home' })
			entries.push({
				label: 'Try/catch',
				hint: 'Handle errors of a group of steps',
				insert: 'trycatch'
			})
		}
		return [
			{ label: 'Actions', items: actions },
			{ label: toolMode ? 'Tools' : 'Flow control', items: entries }
		]
	})
	const entries = $derived.by(() => {
		const items = homeSections.flatMap((section) => section.items)
		if (!query) return items
		if (includeTriggers)
			items.push({ label: 'Triggers', hint: 'Poll for new items', page: 'trigger' })
		// A search lists the items of a group directly, all of them when it names the group.
		const candidates = items.flatMap((item) => {
			if (!('items' in item)) return [item]
			return item.label.toLowerCase().startsWith(query)
				? item.items.map((child) => ({ ...child, inNamedGroup: true }))
				: item.items
		})
		return candidates.filter((item) => {
			if ('inNamedGroup' in item) return true
			if ('page' in item && item.page === 'approval') {
				return [
					item.label.toLowerCase(),
					'approvals',
					'approve',
					'prompt',
					'input',
					'request approval',
					'suspend',
					'resume',
					'wait',
					'pause',
					'callback',
					'webhook',
					'human in the loop'
				].some((term) => term.startsWith(query))
			}
			return (
				item.label.toLowerCase().includes(query) ||
				('insert' in item &&
					item.insert === 'trycatch' &&
					['error', 'except', 'on error', 'handle error'].some((word) => word.startsWith(query))) ||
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
		else if ('items' in entry) toggleGroup(entry.label)
		else if ('sandbox' in entry) newAiSandbox(entry.sandbox)
		else if ('tool' in entry) {
			dispatch(entry.tool)
			dispatch('close')
		} else {
			dispatch('close')
			dispatch('new', { kind: entry.insert })
		}
	}

	const title = $derived.by(() => {
		if (browsingHubFlows)
			return page.app ? `${integrationDisplayName(page.app)} flows` : 'Hub flows'
		if (page.app) return integrationDisplayName(page.app)
		if (page.name === 'hub') return 'Integrations'
		switch (page.name) {
			case 'inline':
				return 'New script'
			case 'workspace':
				return 'Workspace'
			case 'aiagent':
				return 'AI Agent'
			case 'approval':
				return source === 'workspace' ? 'Workspace approvals' : 'Suspend & approval'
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
			if (appMode) return 'Search scripts, flows and agents'
			return hubEnabled ? 'Search steps, scripts and integrations' : 'Search steps and scripts'
		}
		if (browsingHubFlows) return `Search ${title} by name or integration`
		if (page.app) {
			if (appMode) return `Search ${title} scripts${showHubFlows ? ' and flows' : ''}`
			if (selectedKind === 'approval') return `Search ${title} approvals`
			if (selectedKind === 'failure') return `Search ${title} error handlers`
			return `Search ${title} ${selectedKind === 'trigger' ? 'triggers' : 'steps'}`
		}
		if (page.name === 'aiagent') return 'Search saved agents'
		if (source === 'workspace') {
			if (workspaceFilter === 'trigger') return 'Search workspace triggers'
			if (workspaceFilter === 'approval') return 'Search workspace approval scripts'
			if (workspaceFilter === 'agent') return 'Search saved agents'
			if (workspaceFilter === 'all') return 'Search workspace by name or path'
			return workspaceFilter === 'flow' ? 'Search workspace flows' : 'Search workspace scripts'
		}
		if (source === 'inline') return 'Search languages'
		if (page.name === 'approval') return 'Search suspend and approval steps'
		if (page.name === 'trigger') return 'Search triggers and integrations'
		if (showHubFlows) return 'Search integrations, scripts and flows'
		return appMode ? 'Search integrations and scripts' : 'Search integrations and steps'
	})
</script>

{#snippet navigation(hints: Partial<Record<PageName, Snippet | string>> = {})}
	{#snippet rows(items: Entry[], nested = false)}
		{#each items as entry (entry.label)}
			{#if 'items' in entry}
				{@const expanded = expandedGroups.has(entry.label)}
				<div data-step-group={entry.label} class="contents">
					<TopLevelNode
						label={entry.label}
						hint={expanded ? undefined : entry.hint}
						{expanded}
						selected={selected === entry.label}
						onSelect={() => choose(entry)}
					/>
					{#if expanded}
						<div
							role="group"
							aria-label={entry.label}
							class="flex shrink-0 flex-col gap-1 [@media(max-height:544px)]:gap-0"
						>
							{@render rows(entry.items, true)}
						</div>
					{/if}
				</div>
			{:else}
				<TopLevelNode
					label={entry.label}
					hint={('page' in entry && hints[entry.page]) || entry.hint}
					chevron={'page' in entry}
					{nested}
					selected={selected === entry.label}
					onSelect={() => choose(entry)}
				/>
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
					class="px-3 pb-1 text-xs font-normal leading-tight text-secondary {i === 0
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

{#snippet flowResults()}
	{#if browsingHubFlows && hubFlows.status === 'loading'}
		<StepPickerSkeleton label="Loading Hub flows" />
	{:else if browsingHubFlows && !hubFlows.value}
		<div class="p-2 text-xs text-secondary" role="status"
			>Couldn’t load Hub flows. Refresh to try again.</div
		>
	{:else if matchingFlows.length}
		{#if !browsingHubFlows}
			<div class="h-6 shrink-0 px-3 flex items-center justify-between">
				<h3 class="text-xs font-normal text-secondary">Hub flows</h3>
				{#if matchingFlows.length > hubFlowLimit}
					<Button
						unifiedSize="xs"
						variant="subtle"
						onClick={() => open({ name: 'hubflows', app: page.app }, funcDesc)}
						>View all {matchingFlows.length}</Button
					>
				{/if}
			</div>
		{/if}
		{#each browsingHubFlows ? matchingFlows : matchingFlows.slice(0, hubFlowLimit) as { flow_id, summary } (flow_id)}
			{@const path = `hub/flows/${flow_id}`}
			<StepPickerRow
				label={summary}
				title={`${summary} · Hub flow`}
				value={path}
				secondary={!browsingHubFlows}
				kind="flow"
				{path}
				selected={selected === path}
				onSelect={() => dispatch('pickFlow', { path, summary })}
			>
				{#snippet leading()}<RunnableIcon kind="flow" />{/snippet}
			</StepPickerRow>
		{/each}
		{#if !browsingHubFlows && page.app}
			<h3 class="h-6 shrink-0 px-3 flex items-center text-xs font-normal text-secondary">Scripts</h3
			>
		{/if}
	{:else if browsingHubFlows}
		<div class="p-2 text-xs text-secondary" role="status">
			{query ? 'No matching Hub flows.' : 'No flows available on the Hub.'}
		</div>
	{/if}
{/snippet}

<div
	bind:this={picker}
	id="flow-editor-insert-module"
	data-step-home={atStepHome || undefined}
	class="flex flex-col h-full min-h-0 gap-1 max-w-full overflow-clip [container-type:inline-size] [overflow-clip-margin:8px] [&_[role=option]]:duration-0 [&_[role=presentation]]:duration-0 {atStepHome ||
	page.app ||
	page.name === 'approval'
		? '[@media(max-height:544px)]:[&_[data-step-result]]:h-7 [@media(max-height:544px)]:[&_[data-step-list]]:py-0'
		: ''} {small ? 'w-[420px]' : 'w-[460px]'}"
	onwheel={(e) => {
		e.stopPropagation()
	}}
	onmousemove={(event) => inspect(event.target)}
	onfocusin={(event) => inspect(event.target)}
	onkeydown={dismissOnEscape}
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
			{:else if source === 'hub' || source === 'workspace' || page.name === 'approval' || page.name === 'aiagent' || (atRoot && query)}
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
						{#if canAuthor}
							<ToggleButton size="xs" value="inline" label="New script" {item} />
						{/if}
					{/snippet}
				</ToggleButtonGroup>
			{/if}
		</div>
	{/if}

	{#if picker && preview}
		{#key refreshCount.val}
			<StepPreview
				bind:this={stepPreview}
				{picker}
				row={preview.row}
				data={preview.data}
				workspace={ws ?? ''}
				hubCode={customUi?.hubCode !== false && $roleCaps.code}
				{flowGraph}
				onToggle={() => input?.focus()}
			/>
		{/key}
	{/if}
	<div use:slidePage={previous.length + (folder?.depth ?? 0)} class="flex flex-col grow min-h-0">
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
		{:else if browsingHubFlows && showHubFlows}
			<div
				data-step-list
				class="min-h-0 overflow-auto grow min-w-0 py-1 px-0.5 gap-1 flex flex-col"
			>
				{@render flowResults()}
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
					<StepPickerSkeleton label="Loading saved agents" />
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
		{:else}
			<div class="flex flex-col grow min-h-0 min-w-0">
				{#key `${selectedKind}-${source}`}
					<FlowInputsQuick
						{appMode}
						{canAuthor}
						{selectedKind}
						{source}
						disableAi={disableAi || appMode || toolMode || !flowEditorContext?.canWriteFlow?.()}
						navigation={atRoot && entries.length ? navigation : undefined}
						hubFlows={includeHubFlows ? flowResults : undefined}
						onHighlight={(row) => {
							inspect(row)
							input?.focus()
						}}
						{hasHub}
						{includeTriggers}
						includeApprovals={browseSteps}
						{includeFailures}
						{openIntegration}
						showWorkspace={() =>
							open(
								page.name === 'approval'
									? { name: 'approval', tab: 'workspace' }
									: { name: 'workspace' },
								funcDesc
							)}
						{funcDesc}
						workspace={ws ?? ''}
						{showFlows}
						{workspaceAgents}
						app={page.app}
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
