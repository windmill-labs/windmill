<!-- The resources and files a step reads or writes, as captions beside the step: the ones it reads
     above it, the ones it writes below. -->
<script lang="ts">
	import { getContext } from 'svelte'
	import { TriangleAlert } from 'lucide-svelte'
	import { Tooltip } from '$lib/components/meltComponents'
	import AssetGenericIcon from '$lib/components/icons/AssetGenericIcon.svelte'
	import AssetColumnBadges from '$lib/components/assets/AssetColumnBadges.svelte'
	import ExploreAssetButton, { assetCanBeExplored } from '$lib/components/ExploreAssetButton.svelte'
	import {
		assetEq,
		formatAssetKind,
		formatShortAssetPath,
		getAccessType,
		type AssetWithAltAccessType
	} from '$lib/components/assets/lib'
	import type { FlowGraphAssetContext } from '$lib/components/flows/types'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { pluralize } from '$lib/utils'

	interface Props {
		assets: AssetWithAltAccessType[]
		/** Whether these are the assets the step reads or the ones it writes. */
		access: 'r' | 'w'
		/** How many are named before the rest are counted. */
		max?: number
	}

	let { assets, access, max = 2 }: Props = $props()

	const roleCaps = useRoleCapabilities()
	const ctx = getContext<FlowGraphAssetContext | undefined>('FlowGraphAssetContext')

	const shown = $derived(assets.slice(0, max))
	const hidden = $derived(assets.slice(max))

	function metadata(asset: AssetWithAltAccessType) {
		if (asset.kind !== 'resource') return undefined
		return ctx?.val.resourceMetadataCache[asset.path.split('?table=')[0]]
	}

	function verb(asset: AssetWithAltAccessType) {
		switch (getAccessType(asset)) {
			case 'r':
				return 'Reads'
			case 'w':
				return 'Writes'
			case 'rw':
				return 'Reads and writes'
			default:
				return 'Uses'
		}
	}

	function columns(asset: AssetWithAltAccessType) {
		if (!asset.columns) return undefined
		return Object.fromEntries(
			Object.entries(asset.columns).filter(([_, columnAccess]) => columnAccess === access)
		)
	}

	// Hovering an asset marks it wherever the flow uses it.
	function point(asset: AssetWithAltAccessType | undefined) {
		if (ctx) ctx.val.selectedAsset = asset
	}
</script>

{#snippet details(asset: AssetWithAltAccessType)}
	{@const meta = metadata(asset)}
	{@const missing = asset.kind === 'resource' && meta === undefined}
	{@const uses = ctx?.val.computeAssetsCount?.(asset)}
	<div class="flex flex-col items-start gap-1">
		<span class="text-hint">{verb(asset)} · {formatAssetKind({ ...asset, metadata: meta })}</span>
		{#if asset.kind === 'resource' && ctx?.val.resourceEditorDrawer}
			<button
				type="button"
				class="text-left text-accent hover:underline"
				onclick={() => ctx?.val.resourceEditorDrawer?.initEdit(asset.path)}>{asset.path}</button
			>
		{:else}
			<span>{asset.path}</span>
		{/if}
		<AssetColumnBadges columns={columns(asset)} disableTooltip />
		{#if missing}
			<span class="flex items-center gap-1 text-orange-500">
				<TriangleAlert size={12} class="shrink-0" />Could not find this resource
			</span>
		{:else if uses !== undefined && uses > 1}
			<span class="text-hint">Used in {pluralize(uses, 'step')}</span>
		{/if}
		{#if !missing && assetCanBeExplored(asset, meta) && $roleCaps.code}
			<ExploreAssetButton
				{asset}
				_resourceMetadata={meta}
				s3FilePicker={ctx?.val.s3FilePicker}
				workspace={ctx?.val.workspace}
			/>
		{/if}
	</div>
{/snippet}

{#each shown as asset, i (i)}
	{@const marked = assetEq(ctx?.val.selectedAsset, asset)}
	<Tooltip class="flex min-w-0" placement={access === 'r' ? 'top' : 'bottom'}>
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<span
			class={[
				'flex min-w-0 items-center gap-1 rounded-sm bg-surface-secondary px-1 text-2xs leading-4',
				marked ? 'text-accent' : 'text-tertiary'
			]}
			onmouseenter={() => point(asset)}
			onmouseleave={() => point(undefined)}
		>
			<AssetGenericIcon
				assetKind={asset.kind}
				size="12px"
				class={['shrink-0', marked ? 'text-accent' : 'text-hint'].join(' ')}
			/>
			<span class="truncate">{formatShortAssetPath(asset)}</span>
			{#if asset.kind === 'resource' && metadata(asset) === undefined}
				<TriangleAlert size={12} class="shrink-0 text-orange-500" />
			{/if}
		</span>
		{#snippet text()}
			{@render details(asset)}
		{/snippet}
	</Tooltip>
{/each}
{#if hidden.length}
	<Tooltip class="flex shrink-0" placement={access === 'r' ? 'top' : 'bottom'}>
		<span class="rounded-sm bg-surface-secondary px-1 text-2xs leading-4 text-tertiary">
			+{hidden.length}
		</span>
		{#snippet text()}
			<div class="flex flex-col gap-2">
				{#each hidden as asset, i (i)}
					{@render details(asset)}
				{/each}
			</div>
		{/snippet}
	</Tooltip>
{/if}
