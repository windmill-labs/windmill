<script lang="ts">
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import { Loader2, Pencil, Play } from 'lucide-svelte'

	interface Props {
		testOpen: boolean
		/** How the last test run went, shown on the Test side so it reads from Edit mode too. */
		runState?: 'running' | 'success' | 'failure'
		size?: 'sm' | 'md' | 'lg'
		/** For a bar too narrow for the labels. */
		iconOnly?: boolean
		onSelect: (mode: 'edit' | 'test') => void
	}

	let { testOpen, runState = undefined, size = 'md', iconOnly = false, onSelect }: Props = $props()

	const mode = $derived<'edit' | 'test'>(testOpen ? 'test' : 'edit')

	// Bound rather than passed down: the group writes the value it is given, and an unbound
	// prop it has written stops following `testOpen`, which the editor also sets on its own.
	function select(next: string | string[] | null | undefined) {
		if ((next === 'edit' || next === 'test') && next !== mode) onSelect(next)
	}

	const testTooltip = $derived(
		runState === 'running'
			? 'A test run is in progress'
			: runState === 'success'
				? 'The last test run succeeded'
				: runState === 'failure'
					? 'The last test run failed'
					: 'Run the flow and inspect its runs'
	)

	// The page's mode switch: the side that is off steps back further than in a form toggle.
	const sideClass = 'data-[state=on]:shadow-sm data-[state=off]:text-secondary'
	const iconClass = 'group-data-[state=off]:text-secondary'
</script>

<div class="relative flex shrink-0">
	<ToggleButtonGroup bind:selected={() => mode, select} noWFull>
		{#snippet children({ item })}
			<ToggleButton
				value="edit"
				label="Edit"
				icon={Pencil}
				iconProps={{ class: iconClass }}
				tooltip={iconOnly ? 'Edit the flow' : undefined}
				class={sideClass}
				{iconOnly}
				{size}
				{item}
				id="flow-editor-edit-mode"
			/>
			<ToggleButton
				value="test"
				label="Test"
				icon={runState === 'running' ? Loader2 : Play}
				iconProps={{ class: runState === 'running' ? `animate-spin ${iconClass}` : iconClass }}
				tooltip={testTooltip}
				class={sideClass}
				{iconOnly}
				{size}
				{item}
				id="flow-editor-test-flow"
			/>
		{/snippet}
	</ToggleButtonGroup>
	<!-- A dot beside the Test side rather than a coloured icon in it: colour inside a side reads
	     as that side being the selected one. -->
	{#if runState === 'success' || runState === 'failure'}
		<span
			class="pointer-events-none absolute -right-0.5 -top-0.5 size-2 rounded-full ring-2 ring-surface {runState ===
			'success'
				? 'bg-green-500'
				: 'bg-red-500'}"
			data-flow-test-outcome={runState}
		></span>
	{/if}
</div>
