<script lang="ts">
	import { Plug } from 'lucide-svelte'
	import { Button } from './common'
	import AnimatedButton from './common/button/AnimatedButton.svelte'
	import { twMerge } from 'tailwind-merge'

	interface Props {
		connecting: boolean
		id?: undefined | string
		wrapperClasses?: string
		disabled?: boolean
		title?: string
		label?: string
	}

	let {
		connecting,
		id = undefined,
		wrapperClasses = '',
		disabled = false,
		title = undefined,
		label
	}: Props = $props()

	// The ring is masked by an ::after that resolves `background: inherit` up to whatever
	// encloses the button. Give it an opaque ground while animating, or the gradient shows
	// straight through. It can't go on the wrapper itself — the scoped `.gradient-button`
	// rule outranks a utility class there.
	const animating = $derived(connecting)
</script>

<!-- `data-plug-connect`: a dropdown picker ignores presses here, so the plug can close it. -->
<div class="flex {animating ? 'bg-surface rounded-md' : ''}" data-plug-connect>
	{#if label}
		<Button
			{id}
			unifiedSize="xs"
			variant="subtle"
			selected={connecting}
			{title}
			aria-label={title}
			startIcon={{ icon: Plug }}
			{wrapperClasses}
			{disabled}
			on:click
		>
			<span class="truncate max-w-52">{label}</span>
		</Button>
	{:else}
		<AnimatedButton animate={animating} baseRadius="6px" animationDuration="2s" marginWidth="2px">
			<Button
				variant="default"
				btnClasses={twMerge(
					connecting ? 'text-accent' : '',
					'bg-surface hover:bg-surface-hover group/plug-btn overflow-clip flex p-0'
				)}
				on:click
				{disabled}
				{...title ? { title } : {}}
				{...id ? { id } : {}}
				wrapperClasses={twMerge(
					// h-5 matches ButtonType.UnifiedHeightClasses.xs, the height of the
					// static/expression switch it sits next to. Shrink by exactly the animated
					// ring's margin so the footprint holds and nothing beside it shifts.
					animating ? 'h-4 w-7' : 'h-5 w-8',
					'p-0',
					wrapperClasses
				)}
			>
				<Plug size={12} />
			</Button>
		</AnimatedButton>
	{/if}
</div>
