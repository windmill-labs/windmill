<script lang="ts">
	import { displayDate, msToReadableTime } from '$lib/utils'
	import type { CompletedJob, QueuedJob } from '$lib/gen'
	import Badge from './common/badge/Badge.svelte'
	import { isSuspended } from './agentRequest'
	import { forLater } from '$lib/forLater'
	import { Circle } from 'lucide-svelte'
	import NoWorkerWithTagWarning from './runs/NoWorkerWithTagWarning.svelte'
	import QueuePosition from './QueuePosition.svelte'
	import WaitTimeWarning from './common/waitTimeWarning/WaitTimeWarning.svelte'

	const SMALL_ICON_SIZE = 12

	interface Props {
		job: QueuedJob | CompletedJob | undefined
		large?: boolean
		/** Its concurrency limit has held the job back, so a later due time is the next check. */
		heldByConcurrency?: boolean
		/** Why the step the flow is at has not started. */
		stepWaiting?: 'sleep' | 'concurrency'
	}

	let { job, large = false, heldByConcurrency = false, stepWaiting }: Props = $props()

	let failedAndPassed = $derived(job?.flow_status?.continued_on_error ?? [])
	let continuedOnError = $derived(failedAndPassed.filter((f) => !f.caught))
	let caughtErrors = $derived(failedAndPassed.filter((f) => f.caught))
</script>

{#snippet continuedOnErrorBadge()}
	{#if continuedOnError.length > 0}
		<Badge
			{large}
			color="orange"
			title="Failed steps skipped by continue on error: {continuedOnError
				.map((f) => f.id)
				.join(', ')}"
		>
			{continuedOnError.length}{failedAndPassed.length >= 100 ? '+' : ''} failed step{continuedOnError.length >
			1
				? 's'
				: ''} continued
		</Badge>
	{/if}
	{#if caughtErrors.length > 0}
		<Badge
			{large}
			color="gray"
			title="Errors caught by a try/catch step: {caughtErrors.map((f) => f.id).join(', ')}"
		>
			{caughtErrors.length}{failedAndPassed.length >= 100 ? '+' : ''} error{caughtErrors.length > 1
				? 's'
				: ''} caught
		</Badge>
	{/if}
{/snippet}

{#if job && 'success' in job && job.success}
	<div class="flex flex-row flex-wrap gap-1 items-center">
		<Badge {large} color="green">
			Successfully ran in {msToReadableTime(job.duration_ms)}
			{job.is_skipped ? '(Skipped)' : ''}
			{#if job.self_wait_time_ms || job.aggregate_wait_time_ms}
				<WaitTimeWarning
					self_wait_time_ms={job.self_wait_time_ms}
					aggregate_wait_time_ms={job.aggregate_wait_time_ms}
					variant="alert"
				/>
			{/if}
		</Badge>
		{@render continuedOnErrorBadge()}
	</div>
{:else if job && 'success' in job && job.resolved}
	<Badge {large} color="orange" title={job.resolution_note}>
		<!-- `resolved_by` is absent both for an automatic resolution and for a manual one
		     outside EE, so the automatic wording comes from `resolved_automatically`. -->
		{job.canceled ? 'Canceled' : 'Failed'} after {msToReadableTime(job.duration_ms)}, resolved{job.resolved_automatically
			? ' automatically'
			: job.resolved_by
				? ` by ${job.resolved_by}`
				: ''}
		{#if job.self_wait_time_ms || job.aggregate_wait_time_ms}
			<WaitTimeWarning
				self_wait_time_ms={job.self_wait_time_ms}
				aggregate_wait_time_ms={job.aggregate_wait_time_ms}
				variant="alert"
			/>
		{/if}
	</Badge>
{:else if job && 'success' in job}
	<Badge {large} color="red">
		{job.canceled ? 'Canceled' : 'Failed'} after {msToReadableTime(job.duration_ms)}
		{#if job.self_wait_time_ms || job.aggregate_wait_time_ms}
			<WaitTimeWarning
				self_wait_time_ms={job.self_wait_time_ms}
				aggregate_wait_time_ms={job.aggregate_wait_time_ms}
				variant="alert"
			/>
		{/if}
	</Badge>
{:else if job && 'running' in job && job.running && isSuspended(job)}
	<div>
		<Badge {large} color="violet">
			Suspended
			{#if job.flow_status}
				({(job.flow_status?.step ?? 0) + 1} of {job.raw_flow?.modules?.length ?? '?'})
			{/if}
		</Badge>
	</div>
{:else if job && 'running' in job && job.running && stepWaiting}
	<div>
		<Badge {large} color={stepWaiting === 'sleep' ? 'gray' : 'orange'}>
			{stepWaiting === 'sleep' ? 'Sleeping' : 'Step held by concurrency limit'}
		</Badge>
	</div>
{:else if job && 'running' in job && job.running}
	<div class="flex flex-row flex-wrap gap-1 items-center">
		<Badge {large} color="yellow">
			Running
			{#if job.flow_status}
				({(job.flow_status?.step ?? 0) + 1} of {job.raw_flow?.modules?.length ?? '?'})
			{/if}
		</Badge>
		{@render continuedOnErrorBadge()}
	</div>
{:else if job && 'running' in job && heldByConcurrency}
	<div>
		<Badge color="orange" {large} title="Next check by {displayDate(job.scheduled_for, true)}">
			Held by concurrency limit
		</Badge>
	</div>
{:else if job && 'running' in job && 'scheduled_for' in job && job.scheduled_for && forLater(job.scheduled_for)}
	<div>
		<Badge color="blue" {large}>
			Scheduled for {displayDate(job.scheduled_for)}
		</Badge>
	</div>
{:else if job && 'running' in job}
	<div class="flex flex-row gap-1 items-center">
		<Badge color="orange" {large}>Queued</Badge>
		<NoWorkerWithTagWarning tag={job.tag} />
		<QueuePosition jobId={job.id} workspaceId={job.workspace_id} minimal />
	</div>
{:else}
	<Circle size={SMALL_ICON_SIZE} class="text-gray-200" />
{/if}
