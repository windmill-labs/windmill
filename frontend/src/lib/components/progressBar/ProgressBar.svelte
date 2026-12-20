<script lang="ts">
	import { Tween } from 'svelte/motion'
	import { linear } from 'svelte/easing'
	import { twMerge } from 'tailwind-merge'
	import { Hourglass, Loader2 } from 'lucide-svelte'
	import { fade } from 'svelte/transition'
	import type { Snippet } from 'svelte'

	// Remove padding/margin, border radius and titles

	interface Props {
		/** Index of the failed segment, or a failure outside the segments. */
		error?: number | 'flow'
		index: number
		subIndex: number | undefined
		subLength: number | undefined
		nextInProgress?: boolean
		// Used for displaying progress of subjob of flow
		subIndexIsPercent?: boolean
		// Used in individual job test runs
		compact?: boolean
		// Removes `Step 1` and replaces it with `Running`
		hideStepTitle?: boolean
		// Makes the progress bar slimmer with smaller text
		slim?: boolean
		length: number
		class?: string
		textPosition?: 'top' | 'bottom'
		// Optional step ID to display when available
		stepId?: string
		stepSummary?: string
		// Whether to show the step ID
		showStepId?: boolean
		// Special waiting state display
		isWaitingForEvents?: boolean
		// Whether the job was canceled
		isCanceled?: boolean
		// Whether the job is scheduled for later
		isScheduled?: boolean
		// Whether the job was skipped (early-stop labelled as skipped)
		isSkipped?: boolean
		/** Why the next step has not started yet, e.g. a sleep or a concurrency limit. */
		waitingText?: string
		barAction?: Snippet
		/** Rendered after "Failed" when the bar is in its error state. */
		errorAction?: Snippet
		outcome?: Snippet
		/** Shown on hover over each segment, in order: what that segment stands for. */
		segmentTitles?: string[]
		/** A thinner bar whose text row drops "Done" and 100% once a run succeeded, keeping the outcome. */
		quiet?: boolean
	}

	let {
		error = undefined,
		index,
		subIndex,
		subLength,
		nextInProgress = false,
		subIndexIsPercent = false,
		compact = false,
		hideStepTitle = false,
		slim = false,
		length,
		class: className = '',
		textPosition = 'top',
		stepId,
		stepSummary,
		showStepId = false,
		isWaitingForEvents = false,
		isCanceled = false,
		isScheduled = false,
		isSkipped = false,
		waitingText = undefined,
		barAction,
		errorAction,
		outcome,
		segmentTitles = undefined,
		quiet = false
	}: Props = $props()
	let duration = 200

	let percent = new Tween(0, { duration, easing: linear })

	export function resetP() {
		percent.set(0, { duration: 0 })
	}

	$effect(() => {
		percent.set(
			(length
				? index / length + (subIndex && subLength ? subIndex / (subLength ?? 1) / length : 0)
				: 0) * 100
		)
	})

	function getPercent(partIndex: number, _pct: number) {
		if (!length) {
			return 0
		}

		const res = Math.min((percent.current - (partIndex / length) * 100) * length, 100)
		return res
	}

	let finished = $derived(index == length)

	const status: 'error' | 'done' | 'running' = $derived(
		error != undefined ? 'error' : finished ? 'done' : 'running'
	)
	// Violet like a suspended run everywhere else (badges, Recently run).
	let waiting = $derived(status == 'running' && isWaitingForEvents && !isCanceled)
	let fill = $derived(waiting ? 'bg-violet-400' : 'bg-blue-400')
	let quietDone = $derived(quiet && status == 'done' && !isCanceled && !isSkipped)
</script>

<div
	class={twMerge(
		barAction
			? 'grid grid-cols-[minmax(0,1fr)_auto] items-center gap-x-2 gap-y-1'
			: 'flex flex-col gap-1',
		className
	)}
>
	{#if textPosition == 'top'}
		{@render text('top')}
	{/if}
	<!-- {#each state as step, index}
		{index} {JSON.stringify(step)}
	{/each} -->
	<!-- A: {index}, B: {length}
	{#each new Array(length) as _, index (index)}
		{index} -
		{getPercent(index)}
		|
	{/each} -->
	<div
		class={twMerge(
			'flex w-full bg-gray-200 overflow-hidden',
			compact
				? 'rounded-none h-3'
				: quiet
					? 'rounded-full h-1.5'
					: slim
						? 'rounded-full h-2.5'
						: 'rounded-full h-4'
		)}
	>
		{#each new Array(length) as _, partIndex (partIndex)}
			<div
				class="h-full relative border-white {partIndex === 0 ? '' : 'border-l'} w-full"
				title={segmentTitles?.[partIndex]}
			>
				{#if partIndex == index && nextInProgress}
					<div
						class={twMerge(
							'absolute left-0 bottom-0 h-full bg-blue-400/50',
							isCanceled ? '' : ' motion-safe:animate-pulse'
						)}
						style="width: 100%"
						transition:fade={{ duration: 200 }}
					></div>
				{/if}
				{#if partIndex < index - 1}
					<div
						class="absolute left-0 bottom-0 h-full w-full {fill} transition-colors duration-300 ease-in-out"
					></div>
				{:else if partIndex == index - 1 || (partIndex == index && subIndex !== undefined) || error == partIndex}
					<div
						class="absolute left-0 bottom-0 h-full transition-all duration-300 ease-in-out {error ==
						partIndex
							? 'bg-red-400'
							: fill}"
						style="width: {getPercent(partIndex, percent.current)}%"
					></div>
				{/if}
			</div>
		{/each}
	</div>

	{@render barAction?.()}
	{#if textPosition == 'bottom'}
		{@render text('bottom')}
	{/if}
</div>

{#snippet text(position: 'top' | 'bottom')}
	{#if quietDone}
		{#if outcome}
			<div
				class="col-span-full flex min-w-0 flex-wrap items-center gap-x-1 text-xs text-primary"
			>
				{@render outcome()}
			</div>
		{/if}
	{:else if !compact}
		<div
			class="col-span-full flex justify-between items-baseline font-medium transition-colors duration-300 ease-in-out {error !=
				undefined || isCanceled
				? 'text-red-600 dark:text-red-300'
				: waiting
					? 'text-violet-600 dark:text-violet-400'
					: 'text-blue-700 dark:text-blue-200'}"
		>
			<div
				class={twMerge(
					slim ? 'text-xs' : 'text-sm',
					'flex min-w-0 items-center gap-x-1',
					((errorAction && status === 'error') || (outcome && status === 'done')) && 'flex-wrap'
				)}
			>
				{#if waiting}
					<Hourglass size={14} />
				{:else if status == 'running' && !isCanceled && !isScheduled && !isSkipped}
					<Loader2 class="motion-safe:animate-spin" size={14} />
				{/if}
				{#key status + isWaitingForEvents + stepId + isCanceled + isScheduled + isSkipped + waitingText}
					<span class="min-w-0 break-words" in:fade={{ duration: 150 }}>
						{#if status == 'error' && !isCanceled}
							Failed
						{:else if isSkipped}
							Skipped
						{:else if (status == 'done' || status == 'error') && isCanceled}
							Canceled
						{:else if status == 'done'}
							Done
						{:else if isWaitingForEvents}
							Waiting to be resumed
						{:else if isScheduled}
							(not started)
						{:else if waitingText}
							{waitingText}
						{:else if showStepId && stepSummary}
							{isCanceled ? 'Canceled at' : 'Running'} · {stepSummary}
						{:else if showStepId}
							{stepId
								? `${isCanceled ? 'Canceled at' : 'Running'} step '${stepId}'`
								: `${isCanceled ? 'Canceled' : ''}`}
						{:else if hideStepTitle}
							{isCanceled ? 'Canceled' : 'Running'}
						{:else if subIndexIsPercent}
							{(isCanceled ? 'Canceled at ' : '') +
								`Step ${index + 1} (${subIndex !== undefined ? subIndex + '%' : ''})`}
						{:else}
							{(isCanceled ? 'Canceled at ' : '') +
								`Step ${index + 1}${subIndex !== undefined ? `.${subIndex + 1}` : ''}`}
						{/if}
					</span>
				{/key}
				{#if status == 'error' && !isCanceled && errorAction}
					{@render errorAction()}
				{:else if status === 'done' && !isSkipped && !isCanceled && outcome}
					<span>·</span>
					{@render outcome()}
				{/if}
			</div>
			<span
				class={twMerge(
					slim ? 'text-xs' : 'text-sm',
					'shrink-0 pl-1 motion-safe:transition-all duration-200 ease-in-out',
					quiet && errorAction && status === 'error' && !isCanceled && 'sr-only'
				)}
			>
				{#if typeof error === 'number' && !isCanceled && errorAction}
					{quiet ? 'Top-level step' : 'Step'} {error + 1} of {length}
				{:else}
					{percent.current.toFixed(0)}%
				{/if}
			</span>
		</div>
	{/if}
{/snippet}
