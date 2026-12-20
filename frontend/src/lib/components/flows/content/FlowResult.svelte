<script lang="ts">
	import FlowExecutionStatus from '$lib/components/runs/FlowExecutionStatus.svelte'
	import type { Job } from '$lib/gen'
	import FlowCard from '../common/FlowCard.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import type { StateStore } from '$lib/utils'
	import JobDetailHeader from '$lib/components/runs/JobDetailHeader.svelte'
	import RunResult from '$lib/components/runs/RunResult.svelte'
	import LogViewer from '$lib/components/LogViewer.svelte'

	interface Props {
		job?: Job
		isOwner?: boolean
		/** With `isOwner`, the approvals the run waits for are answered here. Left out where they
		 * are answered elsewhere on screen. */
		suspendStatus?: StateStore<Record<string, { job: Job; nb: number }>>
		noEditor: boolean
		onOpenDetails?: () => void
	}

	let { job, isOwner, suspendStatus, noEditor, onOpenDetails }: Props = $props()
</script>

<FlowCard {noEditor} title="Flow result">
	<div class="px-4 py-2">
		{#if job}
			<div class="w-full flex flex-row gap-2 justify-start mb-4">
				<div class="flex-1 min-w-min">
					<JobDetailHeader {job} extraCompact />
				</div>

				<Button variant="default" unifiedSize="md" onClick={onOpenDetails}>Open preview</Button>
			</div>

			{#if isOwner !== undefined && suspendStatus}
				<FlowExecutionStatus
					{job}
					{isOwner}
					innerModules={job?.flow_status?.modules}
					{suspendStatus}
				/>

				<div class="py-2"></div>
			{/if}

			<div class="flex flex-col gap-4 h-full w-full">
				<RunResult
					workspaceId={job.workspace_id}
					result_stream={job['result_stream']}
					jobId={job.id}
					result={'result' in job ? job.result : undefined}
					language={job.language}
					loading={job.type !== 'CompletedJob'}
					isTest={false}
				/>

				<div class="flex flex-col">
					<h3 class="text-xs font-semibold text-emphasis mb-1">Logs</h3>
					<div class="max-h-[400px] rounded-md border overflow-auto">
						<LogViewer
							jobId={job.id}
							duration={job?.['duration_ms']}
							mem={job?.['mem_peak']}
							isLoading={job?.['running'] == false}
							content={job?.logs}
							tag={job?.tag}
						/>
					</div>
				</div>
			</div>
		{:else}
			<p class="p-4 text-secondary text-xs">The flow returns the result of its last step.</p>
		{/if}
	</div>
</FlowCard>
