<script lang="ts">
	import { Section } from './common'
	import RunResult from './runs/RunResult.svelte'
	import type { ComponentProps } from 'svelte'
	import LogViewer from './LogViewer.svelte'
	import { twMerge } from 'tailwind-merge'

	interface Props extends Pick<ComponentProps<typeof RunResult>, 'failure' | 'onInspectFailure'> {
		label?: string
		waitingForExecutor?: boolean
		result: any
		result_stream?: string
		logs: string | undefined
		col?: boolean
		loading: boolean
		filename?: string | undefined
		jobId?: string | undefined
		/** Identifies the run, which `jobId` cannot on the replay page. */
		runKey?: string | undefined
		tag?: string | undefined
		workspaceId?: string | undefined
		refreshLog?: boolean
		downloadLogs?: boolean
		tagLabel?: string | undefined
		/** With `col`, for a caller that stacks this in a scrolling column and so gives it no
		 * height to fill: the result takes the height it needs up to a cap, the logs a set one. */
		ownHeight?: boolean
		/** Drawn in the result's toolbar: an offer to fix a failed script. */
		copilot_fix?: import('svelte').Snippet
	}

	let {
		label,
		failure,
		onInspectFailure,
		waitingForExecutor = false,
		result,
		result_stream,
		logs,
		col = false,
		loading,
		filename = undefined,
		jobId = undefined,
		runKey = undefined,
		tag = undefined,
		workspaceId = undefined,
		downloadLogs = true,
		tagLabel = undefined,
		ownHeight = false,
		copilot_fix = undefined
	}: Props = $props()

	// A column of definite height shares it between the two boxes.
	let fillsColumn = $derived(col && !ownHeight)
</script>

<div
	class={twMerge(
		'grow text-xs',
		!col ? 'grid grid-cols-2 gap-2 overflow-hidden' : 'flex flex-col gap-6 min-h-0',
		col && ownHeight && 'gap-3'
	)}
>
	<RunResult
		{label}
		{failure}
		{onInspectFailure}
		compact
		{fillsColumn}
		{workspaceId}
		{jobId}
		{runKey}
		{filename}
		{result}
		{result_stream}
		{loading}
		{copilot_fix}
	/>
	{#if ownHeight}
		<Section
			small
			collapsable
			label="Logs"
			headerClass="font-normal text-secondary"
			class="flex h-64 flex-col"
		>
			{@render jobLogs()}
		</Section>
	{:else}
		<div class="relative flex flex-col gap-1 {fillsColumn ? 'flex-1 min-h-[400px]' : ''}">
			<span class="text-emphasis text-xs font-semibold">Logs</span>
			{@render jobLogs()}
		</div>
	{/if}
</div>

{#snippet jobLogs()}
	<div class="rounded-md grow min-h-0 border bg-surface-tertiary overflow-hidden">
		<!-- In col mode the caller gives this column a definite height and the log box fills it:
		     a max-h cap of its own would overflow the column and get its tail clipped -->
		<LogViewer
			noMaxH={col}
			{tagLabel}
			download={downloadLogs}
			content={logs ?? ''}
			{jobId}
			isLoading={waitingForExecutor}
			{tag}
		/>
	</div>
{/snippet}
