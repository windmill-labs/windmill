<script lang="ts">
	import { classes } from '$lib/components/common/alert/model'
	import { twMerge } from 'tailwind-merge'
	import Button from '$lib/components/common/button/Button.svelte'
	import { X } from 'lucide-svelte'

	interface Props {
		/** `pending_run` is the odd one: the others report where the arguments in the form came
		 * from and undo that substitution on reject, while this one reports a chat tool call
		 * waiting on the form and declines it. */
		inputSelected: 'history' | 'captures' | 'saved' | 'pending_run' | undefined
		labelColor?: string
		className?: string
		onReject: () => void
	}

	let { inputSelected, className = '', onReject, labelColor = '' }: Props = $props()
</script>

<div class="min-h-[38px]">
	<div
		class={twMerge(
			'rounded-md flex flex-row gap-2 items-center py-1 px-2 w-fit',
			classes['info'].bgClass,
			inputSelected ? '' : 'hidden',
			className
		)}
	>
		<p class={twMerge(classes['info'].descriptionClass, 'text-xs px-2', labelColor)}>
			{#if inputSelected === 'pending_run'}
				The agent wants to run this
			{:else}
				Using {inputSelected === 'history'
					? 'historic'
					: inputSelected === 'captures'
						? 'captures'
						: 'saved'} input arguments
			{/if}
		</p>
		<Button
			unifiedSize="2xs"
			variant="subtle"
			tone="info"
			startIcon={{ icon: X }}
			shortCut={{ key: 'esc', withoutModifier: true }}
			onClick={onReject}
		/>
	</div>
</div>
