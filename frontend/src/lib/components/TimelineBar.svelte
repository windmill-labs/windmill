<script lang="ts">
	import { formatAutoDuration } from './runs/durationAxis'
	import { ExternalLink } from 'lucide-svelte'
	import Popover from './Popover.svelte'

	interface Props {
		/** `none`: a middle piece of a bar split in several. */
		position?: 'center' | 'left' | 'right' | 'none'
		total: number
		min: number | undefined
		started_at: number | undefined
		len: number
		id: string
		running: boolean
		concat?: boolean
		gray?: boolean
		spacerClass?: string
		/** Overrides the default gray/blue bar color (e.g. to mark an approval wait). */
		colorClass?: string
		/** Tooltip label shown on hover instead of the default job link. */
		tooltip?: string
		/** A thin bar with no duration inside it: the caller shows the duration elsewhere. */
		compact?: boolean
		inButton?: boolean
		/** Another bar starts where this one ends, so a narrow bar's outside label would collide with its label. */
		followedByBar?: boolean
	}

	let {
		position = 'center',
		total,
		min,
		started_at,
		len,
		id,
		running,
		concat = false,
		gray = false,
		spacerClass = '',
		colorClass = undefined,
		tooltip = undefined,
		compact = false,
		inButton = false,
		followedByBar = false
	}: Props = $props()
</script>

{#if min && started_at != undefined}
	{#if !concat}
		<span
			style="width: {((started_at - min) / total) * 100}%"
			class="{compact ? 'h-1.5' : 'h-5'} {spacerClass}"
		></span>
	{/if}
	<Popover
		notClickable={inButton}
		style="width: {(len / total) * 100}%"
		class="{compact ? 'h-1.5' : 'h-5'} {compact && len > 0 ? 'min-w-1' : ''} relative {colorClass
			? colorClass
			: gray
				? 'bg-gray-300 dark:bg-gray-600'
				: running
					? 'bg-blue-400/90'
					: 'bg-blue-500/90'} {position == 'left'
			? 'rounded-l-md'
			: position == 'right'
				? 'rounded-r-md'
				: position == 'none'
					? ''
					: 'rounded-md'} center-center text-white text-2xs whitespace-nowrap hover:outline outline-1 outline-black"
	>
		{#snippet text()}
			{#if tooltip}
				<span>{tooltip}</span>
			{:else}
				<a href="/run/{id}" class="inline-flex items-center gap-1" target="_blank"
					>{id} <ExternalLink size={14} /></a
				>
			{/if}
		{/snippet}
		{#if len > 0 && !compact}
			{@const narrow = len / total < 0.09}
			{@const endPos =
				started_at != undefined && min != undefined ? (started_at - min + len) / total : 1}
			{#if !(narrow && followedByBar)}
				<span
					title={formatAutoDuration(len)}
					class={narrow
						? endPos > 0.85
							? 'absolute right-full mr-1 text-primary font-mono'
							: 'absolute left-full ml-2 text-primary font-mono'
						: 'font-mono truncate px-1'}>{formatAutoDuration(len)}</span
				>
			{/if}
		{/if}
	</Popover>
{/if}
