<script lang="ts">
	import { Button } from '$lib/components/common'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import IconedPath from '$lib/components/IconedPath.svelte'
	import { DEFAULT_HUB_BASE_URL, PRIVATE_HUB_MIN_VERSION } from '$lib/hub'
	import { hubBaseUrlStore } from '$lib/stores'
	import type { Item } from '$lib/utils'
	import { Flag, GitFork, Pen, Settings } from 'lucide-svelte'
	import type { Snippet } from 'svelte'

	interface Props {
		path: string
		kind?: 'script' | 'flow' | 'agent'
		hash?: string
		href?: string
		onEdit?: () => void
		onSettings?: () => void
		onFork?: () => void
		forkDisabled?: boolean
		/** Ways to change a source this header has no callback for. */
		editItems?: Item[]
		extraItems?: Item[]
		children?: Snippet
		/** A nested editor can combine the source actions with its own menu. */
		layout?: Snippet<[reference: Snippet, edits: Item[], actions: Item[]]>
	}

	let {
		path,
		kind = 'script',
		hash,
		href,
		onEdit,
		onSettings,
		onFork,
		forkDisabled,
		editItems = [],
		extraItems = [],
		children,
		layout
	}: Props = $props()

	const isHub = $derived(path.startsWith('hub/'))
	const edits: Item[] = $derived.by(() => {
		const actions: Item[] = []
		if (kind === 'script' && !isHub && onEdit) {
			actions.push({
				displayName: layout ? 'Edit shared script' : "Edit the script's code",
				icon: Pen,
				disabled: hash != undefined,
				tooltip: hash != undefined ? 'Unlock the hash to edit' : undefined,
				action: onEdit
			})
		}
		if (!isHub && onSettings) {
			actions.push({
				displayName: layout ? 'Shared script settings' : 'Runtime settings',
				icon: Settings,
				disabled: hash != undefined,
				tooltip: 'Concurrency, cache, timeout, …',
				action: onSettings
			})
		}
		if (onFork) {
			actions.push({
				displayName: layout ? 'Fork into this app' : 'Fork into a new script',
				tooltip: layout
					? undefined
					: 'Edit a copy in this step without changing the original script.',
				icon: GitFork,
				disabled: forkDisabled,
				action: onFork
			})
		}
		return [...actions, ...editItems]
	})
	const otherItems: Item[] = $derived.by(() => {
		const hubVersionId = kind === 'script' && isHub && path.split('/')[1]
		if (!hubVersionId) return extraItems
		const hubBaseUrl =
			Number(hubVersionId) < PRIVATE_HUB_MIN_VERSION ? DEFAULT_HUB_BASE_URL : $hubBaseUrlStore
		return [
			{
				displayName: 'Report issue',
				icon: Flag,
				href: `${hubBaseUrl}/from_version/${hubVersionId}?report_issue=${hubVersionId}`,
				hrefTarget: '_blank'
			},
			...extraItems
		]
	})
	const items = $derived([
		...edits,
		...otherItems.map((item, i) =>
			i === 0 && edits.length ? { ...item, separatorTop: true } : item
		)
	])
</script>

{#snippet reference()}
	{#if href}
		<Button
			{href}
			target="_blank"
			title={path}
			variant="subtle"
			unifiedSize="xs"
			wrapperClasses="min-w-0 shrink"
			btnClasses="max-w-full justify-start px-0"
		>
			<IconedPath {path} {hash} {kind} />
		</Button>
	{:else}
		<IconedPath {path} {hash} {kind} class="!w-auto shrink min-w-0" />
	{/if}
{/snippet}

{#if layout}
	{@render layout(reference, edits, otherItems)}
{:else}
	{@render reference()}
	{#if items.length > 0}
		<DropdownV2
			size="sm"
			placement="bottom-end"
			triggerLabel={kind === 'script'
				? 'Script actions'
				: kind === 'flow'
					? 'Flow actions'
					: 'Agent actions'}
			{items}
		/>
	{/if}
	<div class="flex min-w-[8rem] flex-1">
		{@render children?.()}
	</div>
{/if}
