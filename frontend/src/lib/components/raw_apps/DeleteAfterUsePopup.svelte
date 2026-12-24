<script lang="ts">
	import Toggle from '$lib/components/Toggle.svelte'
	import { Button, SecondsInput } from '$lib/components/common'
	import { Timer } from 'lucide-svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { msToCompactDuration } from '$lib/utils'
	import { autoPlacement } from '@floating-ui/core'

	interface Props {
		delete_after_secs: number | undefined
	}

	let { delete_after_secs = $bindable() }: Props = $props()

	const enabled = $derived(typeof delete_after_secs === 'number' && delete_after_secs >= 0)
	const title = $derived(
		enabled
			? `Job retention: deleted ${delete_after_secs ? `${msToCompactDuration(delete_after_secs * 1000)} after it completes` : 'when it completes'}`
			: 'Job retention'
	)
</script>

<Popover
	floatingConfig={{
		middleware: [
			autoPlacement({
				allowedPlacements: ['bottom-start', 'bottom-end', 'top-start', 'top-end', 'top', 'bottom']
			})
		]
	}}
	closeButton
	contentClasses="block text-primary p-4"
>
	{#snippet triggerButton(props)}
		<Button
			{...props}
			variant={enabled ? 'default' : 'subtle'}
			unifiedSize="sm"
			selected={enabled}
			iconOnly
			startIcon={{ icon: Timer }}
			{title}
			aria-label={title}
		/>
	{/snippet}
	{#snippet content()}
		<div class="mb-3 text-xs font-medium text-emphasis">Job retention</div>
		<Toggle
			checked={enabled}
			on:change={() => {
				delete_after_secs = enabled ? undefined : 0
			}}
			options={{
				right: 'Delete job metadata after the job completes'
			}}
		/>
		<div class="mt-4">
			<span class="text-xs font-medium">Delay before deletion</span>
			<SecondsInput bind:seconds={delete_after_secs} disabled={!enabled} />
			<span class="text-2xs text-tertiary block mt-1">0 = immediate</span>
		</div>
	{/snippet}
</Popover>
