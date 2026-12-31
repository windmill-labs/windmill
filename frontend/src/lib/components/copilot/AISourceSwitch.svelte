<script lang="ts">
	/** "Workspace | AI resource": where an agent's model comes from, the same in every picker. */
	import { Boxes, Building } from 'lucide-svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'

	interface Props {
		onWorkspace: boolean
		onSelect: (onWorkspace: boolean) => void
		disabled?: boolean
		/** Greys out both halves and says why on hover, e.g. where the flow sets the source. */
		fixedReason?: string
		/** Greys out the Workspace half only and says why on hover. */
		workspaceDisabledReason?: string
		/** Stretch to the container; otherwise each half is as wide as the longer label. */
		fullWidth?: boolean
	}

	let {
		onWorkspace,
		onSelect,
		disabled = false,
		fixedReason,
		workspaceDisabledReason,
		fullWidth = false
	}: Props = $props()

	// The selected half's background already marks it; a coloured icon on top is noise.
	const PLAIN_ICON = {
		class: 'group-data-[state=on]:text-primary dark:group-data-[state=on]:text-primary'
	}
</script>

<ToggleButtonGroup
	bind:selected={() => (onWorkspace ? 'workspace' : 'resource'), (v) => onSelect(v === 'workspace')}
	{disabled}
	noWFull={!fullWidth}
	tabListClass={fullWidth ? 'grid grid-cols-2 w-full' : 'grid grid-cols-2'}
>
	{#snippet children({ item })}
		<ToggleButton
			value="workspace"
			icon={Building}
			label="Workspace"
			{item}
			small
			class="w-full"
			iconProps={PLAIN_ICON}
			disabled={!!fixedReason || !!workspaceDisabledReason}
			tooltip={fixedReason ?? workspaceDisabledReason}
		/>
		<ToggleButton
			value="resource"
			icon={Boxes}
			label="AI resource"
			{item}
			small
			class="w-full"
			iconProps={PLAIN_ICON}
			disabled={!!fixedReason}
			tooltip={fixedReason}
		/>
	{/snippet}
</ToggleButtonGroup>
