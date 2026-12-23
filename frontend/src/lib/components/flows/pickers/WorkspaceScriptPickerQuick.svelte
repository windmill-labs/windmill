<script module lang="ts">
	import { FlowService, ScriptService, type HubScriptKind } from '$lib/gen'
	import { createCache } from '$lib/utils'
	import { workspaceItemDisplayPath, type WorkspaceItem } from '$lib/components/workspacePicker'

	type ScriptKind = HubScriptKind | 'preprocessor'
	type Kind = ScriptKind | 'flow' | 'agent' | 'all'
	type StepItem = WorkspaceItem & { scriptKind?: ScriptKind; description?: string }
	export interface WorkspaceAgents {
		items: StepItem[]
		loading: boolean
		failed: boolean
		pick: (path: string) => void
	}

	// Unlike the general workspace picker, specialized steps (e.g. triggers) must match the script
	// kind, and a draft-only script is listed only where deploying the flow can deploy it too.
	const loadItems = createCache(
		async ({
			workspace,
			kind,
			drafts
		}: {
			workspace: string
			kind: Exclude<Kind, 'all' | 'agent'> | 'script,trigger'
			drafts: boolean
			refreshCount: number
			moves: number
			username: string
		}): Promise<StepItem[]> => {
			if (kind === 'flow') {
				const flows = await FlowService.listFlows({ workspace, withoutDescription: true })
				return flows.map(({ path, summary }) => ({ path, summary: summary ?? '', kind: 'flow' }))
			}
			const scripts = await ScriptService.listScripts({
				workspace,
				kinds: kind,
				withoutDescription: true,
				includeDraftOnly: drafts
			})
			return scripts
				.filter(
					(row) =>
						!row.draft_only ||
						// The server's filters do not reach draft-only rows. One without an owner is a legacy
						// workspace draft, which test runs do not use.
						(kind.split(',').includes(row.kind) &&
							row.auto_kind !== 'lib' &&
							!!row.draft_users?.[0]?.username)
				)
				.map((row) => ({
					path: row.path,
					summary: row.summary ?? '',
					kind: 'script',
					scriptKind: row.kind,
					draftOnly: row.draft_only,
					draftPath: row.draft_path
				}))
		},
		{ invalidateMs: 60_000 }
	)
	/** Counts the drafts a pick moved, whose old path a cached list still holds. */
	let moves = 0
</script>

<script lang="ts">
	import { createEventDispatcher, getContext, onDestroy } from 'svelte'
	import { Bot, Building, Code2, Zap } from 'lucide-svelte'
	import DrillPicker from '../../DrillPicker.svelte'
	import {
		scopeChain,
		type DrillBranch,
		type DrillLeaf,
		type DrillNode
	} from '$lib/components/drillPicker'
	import { buildWorkspaceTree, relativizeWorkspacePath } from '$lib/components/workspaceTree'
	import SearchItems from '$lib/components/SearchItems.svelte'
	import { Badge, Button, EmptyState } from '$lib/components/common'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import BarsStaggered from '$lib/components/icons/BarsStaggered.svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import { DraftService } from '$lib/gen'
	import { sendUserToast } from '$lib/toast'
	import { getLinkedDraftsContext, ownScriptDraft } from '../linkedDrafts.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { settleDraft } from '../linkedAgentDrafts'
	import type { FlowEditorContext } from '../types'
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
	// An agent's own editor deploys the agent alone, and a preprocessor always runs deployed.
	const flowEditor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const inFlowEditor = !!getLinkedDraftsContext() && !flowEditor?.agentEditorHost
	const roleCaps = useRoleCapabilities()
	// Only a role that builds whole flows has its script drafts used by them.
	const drafts = $derived(
		inFlowEditor && kind !== 'preprocessor' && $roleCaps.flows === 'full' && $roleCaps.code
	)
	const emptyState = $derived(
		drafts && kind !== 'flow'
			? { ...emptyStates[kind], title: emptyStates[kind].title.replace('deployed ', '') }
			: emptyStates[kind]
	)
	const items = usePromise(
		async () => {
			if (!workspace || !username) return { script: [], flow: [] }
			const options = { workspace, username, refreshCount, drafts, moves }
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
		;[workspace, username, scriptKinds, withFlows, refreshCount, drafts]
		current = undefined
		items.refresh()
	})
	$effect(() => {
		loading = items.status === 'loading' || !!agents?.loading
	})

	function searchText(item: StepItem) {
		if (item.kind === 'agent') return `${item.path} AI agents`
		const text = item.summary
			? `${item.summary} (${workspaceItemDisplayPath(item)})`
			: workspaceItemDisplayPath(item)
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

	const tree = $derived.by(() => {
		const folders = buildWorkspaceTree({
			loaded: { ...items.value, agent: agentItems },
			kinds: ['script', 'flow', 'agent'],
			layout: 'flat'
		})
		prepareRows(folders)
		for (const folder of folders) if (folder.type === 'branch') listNestedItems(folder)
		return folders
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

	let moving = false
	let closed = false
	onDestroy(() => (closed = true))
	async function pick({ path, summary, kind, scriptKind, draftOnly, draftPath }: StepItem) {
		if (moving) return
		if (kind === 'agent') agents?.pick(path)
		else if (kind === 'flow') dispatch('pickFlow', { path, summary })
		else {
			let stepPath = path
			if (draftOnly) {
				moving = true
				try {
					await settleDraft('script', path, workspace)
					// Read again: the list may be a minute old, and does not tell a multi-file script.
					const draft = await ownScriptDraft(path, workspace)
					if (!draft) {
						sendUserToast(
							`${draftPath ?? path} cannot run from a draft. Deploy it first to use it here.`,
							true
						)
						return
					}
					// A new script's draft is stored under a generated path until it deploys to the one it
					// is given. The step has to name the latter, or deploying the script would break it.
					if (draft.path && draft.path !== path) {
						await DraftService.moveDraft({
							workspace,
							kind: 'script',
							path,
							requestBody: { new_path: draft.path }
						})
						stepPath = draft.path
						moves++
					}
				} catch (e) {
					sendUserToast(`Could not add the script: ${e.body ?? e.message}`, true)
					return
				} finally {
					moving = false
				}
				// Closing the picker while the draft moves cancels the pick.
				if (closed) return
			}
			dispatch('pickScript', { path: stepPath, summary, kind: scriptKind })
		}
	}

	function draftOnlyBadge(leaf: DrillLeaf<StepItem>) {
		return leaf.data.draftOnly ? { label: 'Draft only', color: 'indigo' as const } : undefined
	}

	function kindLabel(item: StepItem) {
		return item.kind === 'agent' ? 'AI agent' : item.kind === 'flow' ? 'Flow' : 'Script'
	}

	function previewTitle(item: StepItem) {
		const label =
			item.kind === 'agent'
				? item.path.split('/').pop()
				: item.summary || workspaceItemDisplayPath(item)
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
				stepDisplayPath: item.draftPath,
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

{#snippet draftOnlyHint()}
	<Badge small color="indigo">Draft only</Badge>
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
				label={item.summary || workspaceItemDisplayPath(item)}
				title={previewTitle(item)}
				description={item.description}
				selected={selected === key}
				kind={item.kind}
				secondary={item.scriptKind === 'trigger'}
				path={item.path}
				displayPath={item.draftPath}
				hint={item.draftOnly ? draftOnlyHint : undefined}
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
		<EmptyState compact {...emptyState} />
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
				leaf.data.summary
					? undefined
					: relativizeWorkspacePath(workspaceItemDisplayPath(leaf.data), scope)}
			leafBadge={items.value?.script.some((item) => item.draftOnly) ? draftOnlyBadge : undefined}
		>
			{#snippet leafIcon(leaf)}
				{@render itemIcon(leaf.data)}
			{/snippet}
		</DrillPicker>
	</div>
{/if}
