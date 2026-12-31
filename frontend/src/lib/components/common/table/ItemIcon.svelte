<!--
@component
An item's icon in front of its name: an app's own icon when it has one, else its kind glyph
(`RowIcon`), which also stands in when the app's icon cannot be drawn.
-->
<script lang="ts">
	import type { ComponentProps, Snippet } from 'svelte'
	import RowIcon from './RowIcon.svelte'
	import AppIconBadge from '$lib/components/apps/AppIconBadge.svelte'
	import { asAppIcon } from '$lib/components/apps/appIcon'

	let {
		icon,
		workspace,
		badgeSize,
		fallback,
		...glyph
	}: ComponentProps<typeof RowIcon> & {
		/** The app's icon as the API or a draft holds it; read only for the app kinds. */
		icon?: unknown
		/** The workspace an image icon is served from; without it only a Lucide icon or an image
		 *  held as a data URL is drawn. */
		workspace?: string
		/** The glyph's size plus 2 by default, since a filled square reads smaller than an outline
		 *  glyph of the same size. It is centered in the glyph's box, so app rows keep their
		 *  labels aligned with the rest. */
		badgeSize?: number
		/** Drawn instead of `RowIcon`, for a list that has glyphs of its own. */
		fallback?: Snippet
	} = $props()

	const appIcon = $derived.by(() => {
		if (glyph.kind !== 'app' && glyph.kind !== 'raw_app') return undefined
		const parsed = asAppIcon(icon)
		return parsed?.kind === 'image' && 'hash' in parsed && !workspace ? undefined : parsed
	})
	const size = $derived(glyph.size ?? 16)
</script>

{#snippet kindGlyph()}
	{#if fallback}
		{@render fallback()}
	{:else}
		<RowIcon {...glyph} />
	{/if}
{/snippet}

{#if appIcon}
	<span class="flex shrink-0 items-center justify-center" style="width: {size}px; height: {size}px">
		<AppIconBadge
			icon={appIcon}
			workspace={workspace ?? ''}
			path={glyph.path ?? ''}
			size={badgeSize ?? size + 2}
			fallback={kindGlyph}
		/>
	</span>
{:else}
	{@render kindGlyph()}
{/if}
