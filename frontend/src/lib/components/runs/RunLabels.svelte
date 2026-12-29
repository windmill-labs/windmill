<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import { ListFilterPlus } from 'lucide-svelte'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import type { Job } from '$lib/gen'
	import type { Item } from '$lib/utils'
	import { textWidth, trackFontLoads } from '$lib/utils/textWidth'

	interface Props {
		job: Job
		activeLabel: string | null
		onFilterByLabel: (label: string) => void
		labelWidth: number
	}

	let { job, activeLabel, onFilterByLabel, labelWidth }: Props = $props()

	const GAP = 4
	const LABEL_MAX_WIDTH = 84
	const MORE_LABEL_WIDTH = 30
	// Min width for labels columns is 120px

	// Mirrors the label button below: text-2xs text, gap, 12px icon and 2 * 8px padding.
	// The padding is in px because rem grows with the root font size on wide screens.
	function labelButtonWidth(label: string): number {
		return Math.min(LABEL_MAX_WIDTH, Math.ceil(textWidth(label, 0.7)) + GAP + 12 + 16)
	}

	const labels = $derived(job && Array.isArray(job?.['labels']) ? (job['labels'] as string[]) : [])

	const visibleCount = $derived.by(() => {
		if (labels.length === 0 || labelWidth <= 0) return 0
		if (labels.length === 1) return 1

		trackFontLoads()
		const margin = 20
		let currentWidth = 0
		let count = 0
		for (; count < labels.length; count++) {
			// Check if we need to reserve space for overflow badge
			const needsOverflowBadge = count < labels.length - 1
			const width = labelButtonWidth(labels[count])
			const requiredWidth = width + (needsOverflowBadge ? MORE_LABEL_WIDTH + GAP : 0) + margin
			if (count > 0 && labelWidth - currentWidth < requiredWidth) break
			currentWidth += width + GAP
		}
		return count
	})

	const visibleLabels = $derived(labels.slice(0, visibleCount))
	const hiddenCount = $derived(visibleCount > 0 ? labels.length - visibleCount : 0)

	// Passed as a function so the items are built when the menu opens: a run can have thousands of
	// labels, and reading them all in every row makes the table slow to render.
	function hiddenLabelItems(): Item[] {
		return labels.slice(visibleCount).map((label) => ({
			displayName: label,
			action: () => onFilterByLabel(label),
			icon: ListFilterPlus
		}))
	}
</script>

{#if labels && labels.length > 0}
	<div class="flex flex-row items-center" style="gap: {GAP}px">
		{#each visibleLabels as label}
			<Tooltip openDelay={500} placement="bottom">
				<button
					class={twMerge(
						activeLabel == label ? 'bg-blue-50 dark:bg-blue-900/50' : '',
						'flex flex-row items-center px-[8px] group py-1 rounded-md bg-surface-secondary hover:bg-surface'
					)}
					style="gap: {GAP}px; max-width: {LABEL_MAX_WIDTH}px"
					onclick={() => {
						onFilterByLabel(label)
					}}
				>
					<span class="truncate text-2xs font-normal">{label}</span>
					<ListFilterPlus size={12} class="shrink-0 text-gray-300 group-hover:text-primary" />
				</button>
				{#snippet text()}
					{`Filter by label: ${label}`}
				{/snippet}
			</Tooltip>
		{/each}

		{#if hiddenCount > 0}
			<DropdownV2 placement="bottom-start" items={hiddenLabelItems} customWidth={224}>
				{#snippet buttonReplacement()}
					<button
						class="flex flex-row items-center justify-center px-2 py-1 text-2xs font-semibold hover:bg-surface bg-surface-secondary text-secondary rounded-md"
						style="gap: {GAP}px; width: {MORE_LABEL_WIDTH}px"
					>
						+{hiddenCount}
					</button>
				{/snippet}
			</DropdownV2>
		{/if}
	</div>
{:else}
	<span class="text-2xs text-secondary">-</span>
{/if}
