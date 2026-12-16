<script lang="ts">
	import { resource } from 'runed'
	import { Ban, CircleCheck, CircleX, History, Hourglass, Loader2 } from 'lucide-svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import { Badge, Button, ListRow } from '$lib/components/common'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { InputService, JobService, type Job } from '$lib/gen'
	import { msToReadableTimeShort } from '$lib/utils'

	interface Props {
		/** The flow whose runs are listed, tests and deployed runs alike. */
		path: string
		workspace: string | undefined
		/** The run on screen, marked in the list. */
		shownJobId?: string
		/** The runs known to have stopped at a step, by job id: the list itself cannot tell. */
		partialRuns?: Record<string, string>
		onSelect: (jobId: string) => void
	}

	let { path, workspace, shownJobId = undefined, partialRuns = {}, onSelect }: Props = $props()

	let isOpen = $state(false)
	let popover: Popover | undefined = $state()

	const PAGE = 20

	// Loaded when the list opens, so that it holds the runs made since it last closed.
	const runs = resource(
		() => ({ isOpen, path, workspace }),
		async ({ isOpen, path, workspace }) => {
			if (!isOpen || !path || !workspace) return undefined
			const jobs = await JobService.listJobs({
				workspace,
				scriptPathExact: path,
				jobKinds: 'flow,flowpreview',
				hasNullParent: true,
				perPage: PAGE
			})
			// The list holds no inputs, and they are what tells two runs apart.
			const inputs = await Promise.all(
				jobs.map((job) =>
					InputService.getArgsFromHistoryOrSavedInput({ workspace, jobOrInputId: job.id }).catch(
						() => undefined
					)
				)
			)
			return jobs.map((job, i) => ({ job, inputs: summarize(inputs[i]) }))
		}
	)

	function short(value: unknown): string {
		if (typeof value === 'string') return value.length > 28 ? value.slice(0, 27) + '…' : value
		if (Array.isArray(value)) return `[${value.length} item${value.length === 1 ? '' : 's'}]`
		if (value !== null && typeof value === 'object') return '{…}'
		return String(value)
	}

	function summarize(args: unknown): string {
		if (args === 'WINDMILL_TOO_BIG') return 'Inputs too large to preview'
		if (!args || typeof args !== 'object' || Array.isArray(args)) return 'No input'
		// `_MODULES` carries the flow of a test run, not an input of it.
		const entries = Object.entries(args).filter(([key]) => key !== '_MODULES')
		if (entries.length === 0) return 'No input'
		return entries.map(([key, value]) => `${key}: ${short(value)}`).join(' · ')
	}

	function status(job: Job): { label: string; icon: typeof CircleCheck; class: string } {
		if (job.type === 'QueuedJob') {
			return job.running
				? { label: 'Running', icon: Loader2, class: 'animate-spin text-secondary' }
				: { label: 'Queued', icon: Hourglass, class: 'text-secondary' }
		}
		if (job.canceled) return { label: 'Canceled', icon: Ban, class: 'text-secondary' }
		return 'success' in job && job.success
			? { label: 'Succeeded', icon: CircleCheck, class: 'text-green-600 dark:text-green-400' }
			: { label: 'Failed', icon: CircleX, class: 'text-red-600 dark:text-red-400' }
	}
</script>

<Popover
	closeButton={false}
	bind:this={popover}
	bind:isOpen
	placement="bottom-start"
	usePointerDownOutside
>
	{#snippet trigger()}
		<Button
			variant="default"
			unifiedSize="sm"
			startIcon={{ icon: History }}
			title="Past runs of this flow"
		>
			History
		</Button>
	{/snippet}
	{#snippet content()}
		<div
			class="flex max-h-[420px] w-[26rem] max-w-[calc(100vw-2rem)] flex-col"
			data-flow-test-history
		>
			<div class="shrink-0 border-b px-3 py-2 text-xs font-semibold text-emphasis">
				Runs of this flow
			</div>
			{#if runs.current === undefined}
				<div class="flex items-center gap-2 px-3 py-4 text-xs text-secondary">
					{#if runs.error}
						The runs could not be loaded.
					{:else}
						<Loader2 size={14} class="animate-spin" /> Loading the runs
					{/if}
				</div>
			{:else if runs.current.length === 0}
				<p class="px-3 py-4 text-xs text-secondary">
					No run yet. Fill the inputs and press Run to start the first one.
				</p>
			{:else}
				<div class="flex min-h-0 flex-col gap-0.5 overflow-auto p-1">
					{#each runs.current as { job, inputs } (job.id)}
						{@const state = status(job)}
						<ListRow
							class="px-2 py-1.5 {job.id === shownJobId ? '!bg-surface-selected' : ''}"
							onClick={() => {
								onSelect(job.id)
								popover?.close()
							}}
						>
							{#snippet icon()}
								<state.icon size={16} class={state.class} />
							{/snippet}
							{#snippet title()}
								<span class="text-xs font-medium text-primary">{state.label}</span>
								<span class="text-xs font-normal text-secondary">
									<TimeAgo date={job.started_at ?? job.created_at ?? ''} />
								</span>
								{#if job.type === 'CompletedJob'}
									<span class="text-xs font-normal text-tertiary">
										{msToReadableTimeShort(job.duration_ms, 1)}
									</span>
								{/if}
								{#if job.job_kind === 'flow'}
									<Badge small color="blue">Deployed</Badge>
								{/if}
								{#if partialRuns[job.id]}
									<Badge small color="indigo">Up to {partialRuns[job.id]}</Badge>
								{/if}
								{#if job.id === shownJobId}
									<span class="ml-auto text-2xs font-normal text-secondary">On screen</span>
								{/if}
							{/snippet}
							{#snippet subtitle()}
								{inputs}
							{/snippet}
						</ListRow>
					{/each}
					{#if runs.current.length === PAGE}
						<p class="px-2 py-1 text-2xs text-tertiary">
							The last {PAGE} runs. The Runs page lists the earlier ones.
						</p>
					{/if}
				</div>
			{/if}
		</div>
	{/snippet}
</Popover>
