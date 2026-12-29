<script module lang="ts">
	import { FlowService, ScriptService, type HubScriptKind } from '$lib/gen'
	import { createCache, pluralize } from '$lib/utils'
	import type { WorkspaceItem } from '$lib/components/workspacePicker'

	type ScriptKind = HubScriptKind | 'preprocessor'
	type Kind = ScriptKind | 'flow' | 'agent' | 'all'
	type StepItem = WorkspaceItem & { scriptKind?: ScriptKind; description?: string }
	export interface WorkspaceAgents {
		items: StepItem[]
		loading: boolean
		failed: boolean
		pick: (path: string) => void
	}

	// The general workspace picker includes draft-only items. Flow steps need deployed versions
	// and specialized steps (e.g. triggers) must also match the script kind.
	const loadItems = createCache(
		async ({
			workspace,
			kind
		}: {
			workspace: string
			kind: Exclude<Kind, 'all' | 'agent'> | 'script,trigger'
			refreshCount: number
			username: string
		}): Promise<StepItem[]> => {
			const rows =
				kind === 'flow'
					? await FlowService.listFlows({ workspace, withoutDescription: true })
					: await ScriptService.listScripts({ workspace, kinds: kind, withoutDescription: true })
			return rows.map(
				(row): StepItem => ({
					path: row.path,
					summary: row.summary ?? '',
					kind: kind === 'flow' ? 'flow' : 'script',
					scriptKind: 'kind' in row ? row.kind : undefined
				})
			)
		},
		{ invalidateMs: 60_000 }
	)
</script>

<script lang="ts">
	import { createEventDispatcher } from 'svelte'
	import { Bot, Building, Code2, Users, Zap } from 'lucide-svelte'
	import DrillPicker from '../../DrillPicker.svelte'
	import {
		scopeChain,
		type DrillBranch,
		type DrillLeaf,
		type DrillNode
	} from '$lib/components/drillPicker'
	import { buildWorkspaceTree, relativizeWorkspacePath } from '$lib/components/workspaceTree'
	import SearchItems from '$lib/components/SearchItems.svelte'
	import { Button, EmptyState } from '$lib/components/common'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import BarsStaggered from '$lib/components/icons/BarsStaggered.svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import StepPickerRow from './StepPickerRow.svelte'
	import StepPickerSkeleton from './StepPickerSkeleton.svelte'

	const emptyStates = {
		all: { icon: Building, title: 'No deployed steps' },
		script: { icon: Code2, title: 'No deployed scripts' },
		flow: { icon: BarsStaggered, title: 'No deployed flows' },
		agent: { icon: Bot, title: 'No saved agents' },
		trigger: { icon: Zap, title: 'No deployed trigger scripts' },
		approval: { icon: Code2, title: 'No deployed approval scripts' },
		failure: { icon: Code2, title: 'No deployed error handler scripts' },
		preprocessor: { icon: Code2, title: 'No deployed preprocessor scripts' }
	}

	interface Props {
		workspace: string
		kind: Kind
		includeTriggers: boolean
		showFlows: boolean
		workspaceAgents?: WorkspaceAgents
		filter: string
		refreshCount: number
		selected?: string
		showAll?: () => void
		hideEmpty?: boolean
		loading?: boolean
	}

	let {
		workspace,
		kind,
		includeTriggers,
		showFlows,
		workspaceAgents,
		filter,
		refreshCount,
		selected,
		showAll,
		hideEmpty,
		loading = $bindable()
	}: Props = $props()
	const dispatch = createEventDispatcher()
	const user = useOperatingUser()
	const username = $derived(user.current?.username)
	const scriptKinds = $derived(
		kind === 'all' ? (includeTriggers ? 'script,trigger' : 'script') : kind
	)
	const withFlows = $derived(kind === 'flow' || (kind === 'all' && showFlows))
	const agents = $derived(kind === 'all' || kind === 'agent' ? workspaceAgents : undefined)
	const agentItems = $derived(agents?.items ?? [])
	const items = usePromise(
		async () => {
			if (!workspace || !username) return { script: [], flow: [] }
			const options = { workspace, username, refreshCount }
			const [script, flow] = await Promise.all([
				scriptKinds === 'flow' || scriptKinds === 'agent'
					? []
					: loadItems({ ...options, kind: scriptKinds }),
				withFlows ? loadItems({ ...options, kind: 'flow' }) : []
			])
			return { script, flow }
		},
		{ loadInit: false }
	)
	$effect(() => {
		;[workspace, username, scriptKinds, withFlows, refreshCount]
		current = undefined
		items.refresh()
	})
	$effect(() => {
		loading = items.status === 'loading' || !!agents?.loading
	})

	function searchText(item: StepItem) {
		if (item.kind === 'agent') return `${item.path} AI agents`
		const text = item.summary ? `${item.summary} (${item.path})` : item.path
		return item.scriptKind === 'trigger' ? `${text} trigger` : text
	}

	function prepareRows(nodes: DrillNode<StepItem>[]) {
		let scripts = 0
		let flows = 0
		let agents = 0
		let triggers = 0
		for (const node of nodes) {
			if (node.type === 'branch') {
				const count = prepareRows(node.children)
				scripts += count.scripts
				flows += count.flows
				agents += count.agents
				triggers += count.triggers
				node.badge = [
					count.scripts && `${count.scripts} script${count.scripts === 1 ? '' : 's'}`,
					count.flows && `${count.flows} flow${count.flows === 1 ? '' : 's'}`,
					count.agents && `${count.agents} agent${count.agents === 1 ? '' : 's'}`,
					count.triggers && `${count.triggers} trigger${count.triggers === 1 ? '' : 's'}`
				]
					.filter(Boolean)
					.join(' · ')
			} else {
				node.searchableText = searchText(node.data)
				node.secondary = undefined
				if (node.data.kind === 'flow') flows++
				else if (node.data.kind === 'agent') agents++
				else if (node.data.scriptKind === 'trigger') triggers++
				else scripts++
			}
		}
		return { scripts, flows, agents, triggers }
	}

	/** Lists, after a folder's own entries, every item of its subfolders, so a nested item is one
	 * click from the folder. The copies share their original's key: search dedupes leaves by key,
	 * and the counts are taken before this runs, so neither sees an item twice. */
	function listNestedItems(branch: DrillBranch<StepItem>) {
		const nested: DrillLeaf<StepItem>[] = []
		function collect(nodes: DrillNode<StepItem>[], dir: string) {
			for (const node of nodes) {
				if (node.type === 'leaf' && dir)
					nested.push({
						...node,
						secondary: node.data.summary ? dir.slice(1) : undefined,
						section: 'In subfolders'
					})
			}
			for (const node of nodes) {
				if (node.type === 'branch') collect(node.children, `${dir}/${node.label}`)
			}
		}
		const subfolders = branch.children.filter((node) => node.type === 'branch')
		collect(subfolders, '')
		subfolders.forEach(listNestedItems)
		branch.children = [...branch.children, ...nested]
	}

	/** Like the home tree: the user's own space, then everyone else's behind one row, then folders. */
	function groupOtherUsers(roots: DrillNode<StepItem>[]): DrillNode<StepItem>[] {
		const own = roots.filter((node) => node.label === `u/${username}`)
		const others = roots.filter((node) => node.label.startsWith('u/') && !own.includes(node))
		if (!others.length) return roots
		return [
			...own,
			{
				type: 'branch',
				key: 'other-users',
				label: 'Other users',
				icon: Users,
				badge: pluralize(others.length, 'user'),
				children: others
			},
			...roots.filter((node) => !node.label.startsWith('u/'))
		]
	}

	const tree = $derived.by(() => {
		const folders = buildWorkspaceTree({
			loaded: { ...items.value, agent: agentItems },
			kinds: ['script', 'flow', 'agent'],
			layout: 'flat'
		})
		prepareRows(folders)
		for (const folder of folders) if (folder.type === 'branch') listNestedItems(folder)
		return groupOtherUsers(folders)
	})
	let scope = $state<string[]>([])
	const allItems = $derived(
		items.value && [...items.value.script, ...items.value.flow, ...agentItems]
	)
	const limit = 2
	let matches = $state<StepItem[]>()
	type DrillPickerHandle = {
		handleKeydown: (event: KeyboardEvent) => void
		getBreadcrumb: () => { label: string; goUp: () => void } | undefined
	}
	let picker = $state<DrillPickerHandle>()
	let current = $state.raw<{ item: StepItem; row: HTMLElement }>()

	export function handleKeydown(event: KeyboardEvent) {
		picker?.handleKeydown(event)
	}

	export function getBreadcrumb() {
		const breadcrumb = picker?.getBreadcrumb()
		return breadcrumb && { ...breadcrumb, depth: scope.length }
	}

	function pick({ path, summary, kind, scriptKind }: StepItem) {
		if (kind === 'agent') agents?.pick(path)
		else if (kind === 'flow') dispatch('pickFlow', { path, summary })
		else dispatch('pickScript', { path, summary, kind: scriptKind })
	}

	function kindLabel(item: StepItem) {
		return item.kind === 'agent' ? 'AI agent' : item.kind === 'flow' ? 'Flow' : 'Script'
	}

	function previewTitle(item: StepItem) {
		const label = item.kind === 'agent' ? item.path.split('/').pop() : item.summary || item.path
		return item.scriptKind === 'trigger'
			? `Trigger (runs first) · ${label}`
			: `${label} · ${kindLabel(item)}`
	}

	export function getPreview() {
		if (!picker || !current) return undefined
		const { item, row } = current
		return {
			row,
			data: {
				stepTitle: previewTitle(item),
				stepDescription: item.description,
				stepPath: item.path,
				stepKind: item.kind
			}
		}
	}
</script>

{#snippet itemIcon(item: StepItem)}
	{#if item.scriptKind === 'trigger'}
		<Zap size={16} class="shrink-0" aria-hidden="true" />
		<span class="sr-only">Trigger (runs first)</span>
	{:else}
		<span aria-hidden="true"><RowIcon kind={item.kind} size={16} /></span>
		<span class="sr-only">{kindLabel(item)}</span>
	{/if}
{/snippet}

{#if items.status === 'error' || (kind === 'agent' && agents?.failed)}
	<div class="text-xs text-secondary text-center py-2 px-3" class:grow={!showAll} role="status">
		Couldn’t load workspace items. Refresh to try again.
	</div>
{:else if showAll}
	<!-- Enter immediately picks the first row across workspace and Hub results. -->
	<SearchItems
		{filter}
		items={allItems}
		bind:filteredItems={matches}
		f={searchText}
		defer={false}
	/>
	{#if matches?.length}
		<div class="h-6 shrink-0 px-3 flex items-center justify-between">
			<h3 class="text-xs font-normal text-secondary">Workspace</h3>
			{#if matches.length > limit}
				<Button unifiedSize="xs" variant="subtle" onClick={showAll}
					>View all {matches.length}</Button
				>
			{/if}
		</div>
		{#each matches.slice(0, limit) as item (item.kind + item.path)}
			{@const key = `${item.kind}/${item.path}`}
			<StepPickerRow
				value={key}
				label={item.summary || item.path}
				title={previewTitle(item)}
				description={item.description}
				selected={selected === key}
				kind={item.kind}
				secondary={item.scriptKind === 'trigger'}
				path={item.path}
				onSelect={() => pick(item)}
			>
				{#snippet leading()}{@render itemIcon(item)}{/snippet}
			</StepPickerRow>
		{/each}
	{:else if !hideEmpty && items.status === 'ok' && !agents?.loading}
		<div class="text-xs text-secondary text-center py-2 px-3" role="status">No matching steps.</div>
	{/if}
{:else if items.status !== 'ok' || (!tree.length && agents?.loading)}
	<div class="flex-1 min-h-0 overflow-hidden px-0.5 py-1">
		<StepPickerSkeleton label="Loading workspace items" />
	</div>
{:else if !tree.length}
	<div class="grid min-h-0 flex-1 overflow-y-auto px-0.5 py-1" role="status">
		<EmptyState compact {...emptyStates[kind]} />
	</div>
{:else}
	<div class="flex-1 min-h-0">
		<DrillPicker
			bind:this={picker}
			{tree}
			flush
			uniformRows
			autoFocus={false}
			externalFilter={filter}
			searchWithinScope
			externalBreadcrumb
			initialScope={scopeChain(tree, scope).map((branch) => branch.key)}
			onScopeChange={(path) => (scope = path)}
			onPick={(leaf) => pick(leaf.data)}
			onHighlight={(node, row) => {
				current = node?.type === 'leaf' && row ? { item: node.data, row } : undefined
			}}
			leafSecondary={(leaf, scope) =>
				leaf.data.summary ? undefined : relativizeWorkspacePath(leaf.data.path, scope)}
		>
			{#snippet leafIcon(leaf)}
				{@render itemIcon(leaf.data)}
			{/snippet}
		</DrillPicker>
	</div>
{/if}
