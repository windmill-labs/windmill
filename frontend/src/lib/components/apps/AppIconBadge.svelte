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
	// About two thirds of the badge, with an even gap: an odd one puts the glyph on a half pixel,
	// which the browser snaps to a whole one, a visible pixel off-centre in a 14px badge.
	const glyphSize = $derived(size - 2 * Math.round(size * 0.17))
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
				<Glyph size={glyphSize} color="#ffffff" strokeWidth={2.25} />
			</span>
		{:else}
			{@render fallback?.()}
		{/if}
	{/await}
{:else if imageSrc && failedSrc !== imageSrc}
	<img
		src={imageSrc}
		alt=""
		class="block max-w-none shrink-0 rounded-[22%] object-cover"
		style="width: {size}px; height: {size}px"
		onerror={() => (failedSrc = imageSrc)}
	/>
{:else}
	{@render fallback?.()}
{/if}
