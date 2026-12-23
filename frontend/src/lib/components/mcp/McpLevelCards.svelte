<script lang="ts">
	import { RadioCard } from '$lib/components/common'
	import type { ToolsetLevel } from './toolsets.svelte'
	import { ACCESS_HINTS } from './workspaceAccess'

	interface Props {
		levels: { value: ToolsetLevel; label: string }[]
		selected: string | undefined
		disabled?: boolean
		onSelect: (level: ToolsetLevel) => void
	}

	let { levels, selected, disabled = false, onSelect }: Props = $props()
</script>

<div class="flex flex-col gap-2" role="radiogroup" aria-label="What it can do">
	{#each levels as l (l.value)}
		<RadioCard
			label={l.label}
			description={ACCESS_HINTS[l.value]}
			selected={selected === l.value}
			{disabled}
			onSelect={() => onSelect(l.value)}
		/>
	{/each}
</div>
