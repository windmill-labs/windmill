<script module lang="ts">
	import { FlowService, ScriptService, type HubScriptKind } from '$lib/gen'
	import { createCache } from '$lib/utils'
	import type { WorkspaceItem } from '$lib/components/workspacePicker'

	type ScriptKind = HubScriptKind | 'preprocessor'
	type Kind = ScriptKind | 'flow' | 'all'

	// The general workspace picker includes draft-only items. Flow steps need deployed versions
	// and specialized steps (e.g. triggers) must also match the script kind.
	const loadItems = createCache(
		async ({
			workspace,
			kind
		}: {
			workspace: string
			kind: Exclude<Kind, 'all'>
			refreshCount: number
			username: string
		}): Promise<WorkspaceItem[]> => {
			const rows =
				kind === 'flow'
					? await FlowService.listFlows({ workspace, withoutDescription: true })
					: await ScriptService.listScripts({ workspace, kinds: kind, withoutDescription: true })
			return rows.map(
				({ path, summary }): WorkspaceItem => ({
					path,
					summary: summary ?? '',
					kind: kind === 'flow' ? 'flow' : 'script'
				})
			)
		},
		{ invalidateMs: 60_000 }
	)
</script>

<script lang="ts">
	import { createEventDispatcher } from 'svelte'
	import DrillPicker from '../../DrillPicker.svelte'
	import { leafHaystack, scopeChain, type DrillNode } from '$lib/components/drillPicker'
	import { buildWorkspaceTree, relativizeWorkspacePath } from '$lib/components/workspaceTree'
	import SearchItems from '$lib/components/SearchItems.svelte'
	import { Button, Skeleton } from '$lib/components/common'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import StepPickerRow from './StepPickerRow.svelte'

	interface Props {
		workspace: string
		kind: Kind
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
	const items = usePromise(
		async () => {
			if (!workspace || !username) return { script: [], flow: [] }
			const options = { workspace, username, refreshCount }
			const [script, flow] = await Promise.all([
				kind === 'flow' ? [] : loadItems({ ...options, kind: kind === 'all' ? 'script' : kind }),
				kind === 'flow' || kind === 'all' ? loadItems({ ...options, kind: 'flow' }) : []
			])
			return { script, flow }
		},
		{ loadInit: false }
	)
	$effect(() => {
		;[workspace, username, kind, refreshCount]
		current = undefined
		items.refresh()
	})
	$effect(() => {
		loading = items.status === 'loading'
	})

	function prepareRows(nodes: DrillNode<WorkspaceItem>[]) {
		let scripts = 0
		let flows = 0
		for (const node of nodes) {
			if (node.type === 'branch') {
				const count = prepareRows(node.children)
				scripts += count.scripts
				flows += count.flows
				node.badge = [
					count.scripts && `${count.scripts} script${count.scripts === 1 ? '' : 's'}`,
					count.flows && `${count.flows} flow${count.flows === 1 ? '' : 's'}`
				]
					.filter(Boolean)
					.join(' · ')
			} else {
				node.searchableText = leafHaystack(node)
				node.secondary = undefined
				if (node.data.kind === 'flow') flows++
				else scripts++
			}
		}
		return { scripts, flows }
	}

	const tree = $derived.by(() => {
		const folders = buildWorkspaceTree({
			loaded: items.value ?? {},
			kinds: ['script', 'flow'],
			layout: 'flat'
		})
		prepareRows(folders)
		return folders
	})
	let scope = $state<string[]>([])
	const allItems = $derived(items.value && [...items.value.script, ...items.value.flow])
	const limit = 2
	let matches = $state<WorkspaceItem[]>()
	type DrillPickerHandle = {
		handleKeydown: (event: KeyboardEvent) => void
		highlight: (key: string) => void
		getBreadcrumb: () => { label: string; goUp: () => void } | undefined
	}
	let picker = $state<DrillPickerHandle>()
	let current = $state.raw<DrillNode<WorkspaceItem>>()

	export function handleKeydown(event: KeyboardEvent) {
		picker?.handleKeydown(event)
	}

	export function getBreadcrumb() {
		return picker?.getBreadcrumb()
	}

	export function highlight(key: string) {
		picker?.highlight(key)
	}

	function pick({ path, summary, kind: type }: WorkspaceItem) {
		if (type === 'flow') dispatch('pickFlow', { path, summary })
		else dispatch('pickScript', { path, summary, kind: kind === 'all' ? 'script' : kind })
	}

	export function getPreview() {
		if (!current) return undefined
		if (current.type === 'branch')
			return {
				stepResult: current.key,
				stepTitle: current.label,
				stepDescription: 'Press → or Enter to open this folder. Press ← to go back.'
			}
		const { path, summary, kind } = current.data
		return {
			stepResult: current.key,
			stepTitle: `${summary || path} · ${kind === 'flow' ? 'Flow' : 'Script'}`,
			stepPath: path,
			stepKind: kind
		}
	}
</script>

{#snippet itemIcon(item: WorkspaceItem)}
	<span aria-hidden="true"><RowIcon kind={item.kind} size={16} /></span>
	<span class="sr-only">{item.kind === 'flow' ? 'Flow' : 'Script'}</span>
{/snippet}

{#if items.status === 'error'}
	<div class="text-xs text-secondary text-center py-2 px-3" role="status">
		Couldn’t load workspace items. Refresh to try again.
	</div>
{:else if showAll}
	<SearchItems
		{filter}
		items={allItems}
		bind:filteredItems={matches}
		f={(item) => (item.summary ? `${item.summary} (${item.path})` : item.path)}
	/>
	{#if matches?.length}
		<div
			class="h-6 shrink-0 px-3 flex items-center justify-between text-xs font-medium text-secondary"
		>
			Workspace
			{#if matches.length > limit}
				<Button unifiedSize="xs" variant="subtle" onClick={showAll}
					>View all {matches.length}</Button
				>
			{/if}
		</div>
		{#each matches.slice(0, limit) as item (item.kind + item.path)}
			{@const key = `${item.kind}/${item.path}`}
			{@const type = item.kind === 'flow' ? 'Flow' : 'Script'}
			<StepPickerRow
				value={key}
				label={item.summary || item.path}
				title={`${item.summary || item.path} · ${type}`}
				selected={selected === key}
				kind={item.kind}
				path={item.path}
				onSelect={() => pick(item)}
			>
				{#snippet leading()}{@render itemIcon(item)}{/snippet}
			</StepPickerRow>
		{/each}
	{:else if !hideEmpty && items.status === 'ok'}
		<div class="text-xs text-secondary text-center py-2 px-3" role="status">No matching steps.</div>
	{/if}
{:else if items.status !== 'ok'}
	<Skeleton layout={[0.5, [1.5]]} />
{:else if !tree.length}
	<div class="text-xs text-secondary text-center py-2 px-3" role="status">
		{#if kind === 'all'}
			No scripts or flows have been deployed in this workspace.
		{:else if kind === 'flow'}
			No flows have been deployed in this workspace.
		{:else}
			No deployed {kind === 'script' ? '' : kind === 'failure' ? 'error handler' : kind} scripts found
			in this workspace.
		{/if}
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
			externalBreadcrumb
			initialScope={scopeChain(tree, scope).map((branch) => branch.key)}
			onScopeChange={(path) => (scope = path)}
			onPick={(leaf) => pick(leaf.data)}
			onHighlight={(node) => (current = node)}
			leafSecondary={(leaf, scope) =>
				leaf.data.summary ? undefined : relativizeWorkspacePath(leaf.data.path, scope)}
		>
			{#snippet leafIcon(leaf)}
				{@render itemIcon(leaf.data)}
			{/snippet}
		</DrillPicker>
	</div>
{/if}
