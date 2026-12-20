<script module lang="ts">
	import { JobService, type Job } from '$lib/gen'

	// A finished run is immutable. Keep only the last opened group while the
	// viewer owns this job, including when a phone swaps the graph and details.
	const lastGroup = new WeakMap<Job, { key: string; output: Promise<unknown> }>()

	function loadGroup(job: Job | undefined, workspace: string, flowJobId: string, nodeId: string) {
		const key = JSON.stringify([workspace, flowJobId, nodeId])
		const cached = job && lastGroup.get(job)
		if (cached?.key === key) return cached.output
		const output = JobService.resultById({ workspace, flowJobId, nodeId })
		if (job?.type === 'CompletedJob') {
			lastGroup.set(job, { key, output })
			output.catch(() => {
				if (lastGroup.get(job)?.output === output) lastGroup.delete(job)
			})
		}
		return output
	}
</script>

<script lang="ts">
	import { groupResultRows } from './iterationRun'
	import { Section } from '$lib/components/common'
	import type { FlowModule } from '$lib/gen'
	import type { GraphModuleState } from '$lib/components/graph'
	import RunResult from '$lib/components/runs/RunResult.svelte'
	import { resultLabel } from '$lib/components/runs/resultLabel'

	let {
		state,
		job,
		fold = false,
		step,
		workspace
	}: {
		state: GraphModuleState
		job?: Job
		fold?: boolean
		step: FlowModule
		workspace: string | undefined
	} = $props()

	const branches = $derived(step.value.type === 'branchall')
	const id = $derived(step.id)
	const count = $derived(state.flow_jobs?.length ?? 0)
	const owner = $derived(state.flow_jobs_owner)
	const finished = $derived(state.type === 'Success' || state.type === 'Failure')
	const unit = $derived(
		branches ? (count === 1 ? 'branch' : 'branches') : count === 1 ? 'iteration' : 'iterations'
	)
	const label = $derived(`${resultLabel('Step', state.type)} · ${count} ${unit}`)

	// The selected child's result is just one part of this step. Unopened iterations
	// need not have loaded, so ask the containing job for the actual combined value.
	const output = $derived(
		finished && workspace && owner && count ? loadGroup(job, workspace, owner, id) : undefined
	)
</script>

{#snippet content()}
	{#if !finished}
		<p class="text-xs text-secondary">The combined result will appear when this step finishes.</p>
	{:else if count === 0 && state.type === 'Success'}
		<RunResult {label} compact result={[]} />
	{:else if output}
		{#await output}
			<p class="text-xs text-secondary">Loading results from {count} {unit}…</p>
		{:then result}
			<RunResult
				{label}
				compact
				workspaceId={workspace}
				{result}
				runKey={owner}
				summaryRows={groupResultRows(step, state, result, job)}
			/>
		{:catch}
			<p class="text-xs text-secondary"
				>Could not load the combined result. Open an individual {branches ? 'branch' : 'iteration'} to
				inspect it.</p
			>
		{/await}
	{:else}
		<p class="text-xs text-secondary">No combined result available.</p>
	{/if}
{/snippet}

{#if fold && finished && count > 10}
	{#key owner + ':' + id}
		<Section
			compact
			small
			label={`Results from ${count} ${unit}`}
			collapsable
			initiallyCollapsed
			headerClass="text-secondary font-normal"
		>
			{@render content()}
		</Section>
	{/key}
{:else}
	{@render content()}
{/if}
