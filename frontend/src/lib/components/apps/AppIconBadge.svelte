<!--
@component
An app's icon at a given size: its Lucide icon on its color, or its image. Renders `fallback`
when the icon cannot be drawn, so a caller passes the kind glyph it would show without one.
-->
<script lang="ts">
	import type { Snippet } from 'svelte'
	import { appIconImageSrc, type AppIcon } from './appIcon'

	let {
		icon,
		workspace,
		path,
		size = 16,
		fallback
	}: {
		icon: AppIcon
		workspace: string
		path: string
		size?: number
		fallback?: Snippet
	} = $props()

	const lucide = $derived(
		icon.kind === 'lucide'
			? import('./lucideByName').then((m) => m.loadLucideIcon(icon.name))
			: undefined
	)
	const imageSrc = $derived(
		icon.kind === 'image' ? appIconImageSrc(icon, workspace, path) : undefined
	)
	let failedSrc: string | undefined = $state()
</script>

{#if icon.kind === 'lucide'}
	{#await lucide}
		<span
			class="block shrink-0 rounded-[22%]"
			style="width: {size}px; height: {size}px; background: {icon.color}"
		></span>
	{:then Glyph}
		{#if Glyph}
			<span
				class="flex shrink-0 items-center justify-center rounded-[22%]"
				style="width: {size}px; height: {size}px; background: {icon.color}"
			>
				<Glyph size={Math.round(size * 0.66)} color="#ffffff" strokeWidth={2.25} />
			</span>
		{:else}
			{@render fallback?.()}
		{/if}
	{/await}
{:else if imageSrc && failedSrc !== imageSrc}
	<img
		src={imageSrc}
		alt=""
		class="block shrink-0 rounded-[22%] object-cover"
		style="width: {size}px; height: {size}px"
		onerror={() => (failedSrc = imageSrc)}
	/>
{:else}
	{@render fallback?.()}
{/if}
