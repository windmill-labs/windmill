<script lang="ts">
	import FlowStatusWaitingForEvents from '../FlowStatusWaitingForEvents.svelte'
	import AgentApprovalRequest from '../AgentApprovalRequest.svelte'
	import { pendingAgentApproval } from '../agentRequest'
	import type { FlowStatusModule, Job } from '$lib/gen'
	import { type StateStore } from '$lib/utils'
	import { fade, slide } from 'svelte/transition'

	interface Props {
		job: Job
		isOwner: boolean
		innerModules: FlowStatusModule[] | undefined
		suspendStatus: StateStore<Record<string, { job: Job; nb: number }>>
		/** Inside a card of its own (the run's approvals): no frame of its own. */
		embedded?: boolean
	}

	let { job, isOwner, suspendStatus, embedded = false }: Props = $props()

	const isWaitingForEvents = $derived(
		job?.flow_status?.modules?.[job?.flow_status?.step]?.type === 'WaitingForEvents'
	)
	const isSuspended = $derived(suspendStatus.val && Object.keys(suspendStatus.val).length > 0)

	const pendingApproval = $derived(pendingAgentApproval(job))

	const anyStatusActive = $derived(isWaitingForEvents || isSuspended || !!pendingApproval)
</script>

{#if job && anyStatusActive}
	<div
		class="{embedded
			? ''
			: 'rounded-md border shadow-md p-4 bg-surface-tertiary'} flex flex-col justify-center"
		transition:slide={{ duration: 150 }}
	>
		{#if isWaitingForEvents}
			<FlowStatusWaitingForEvents workspaceId={job.workspace_id} {job} {isOwner} />
		{:else if pendingApproval}
			{#key pendingApproval.action.call_id}
				<AgentApprovalRequest
					workspaceId={job.workspace_id ?? ''}
					agentJobId={pendingApproval.agentJobId}
					request={pendingApproval.action}
					pending
				/>
			{/key}
		{:else if isSuspended}
			<div class="flex gap-2 flex-col" in:fade={{ duration: 150 }}>
				{#each Object.values(suspendStatus.val) as suspendCount (suspendCount.job.id)}
					<div>
						<div class="text-sm">
							Waiting for {suspendCount.nb}
							{suspendCount.nb === 1 ? 'event' : 'events'}
						</div>
						<FlowStatusWaitingForEvents
							job={suspendCount.job}
							workspaceId={suspendCount.job.workspace_id}
							{isOwner}
						/>
					</div>
				{/each}
			</div>
		{/if}
	</div>
{/if}
