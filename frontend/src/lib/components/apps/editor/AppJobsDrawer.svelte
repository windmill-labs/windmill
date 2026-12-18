<script lang="ts">
	import { Badge, Drawer, DrawerContent, ListRow, Tab, Tabs } from '$lib/components/common'
	import Button from '$lib/components/common/button/Button.svelte'
	import DisplayResult from '$lib/components/DisplayResult.svelte'
	import FlowProgressBar from '$lib/components/flows/FlowProgressBar.svelte'
	import FlowStatusViewer from '$lib/components/FlowStatusViewer.svelte'
	import JobArgs from '$lib/components/JobArgs.svelte'
	import LogViewer from '$lib/components/LogViewer.svelte'

	import { BellOff, Loader2, RefreshCw } from 'lucide-svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import { truncateRev, isFlowPreview } from '../../../utils'

	import PanelSection from './settingsPanel/common/PanelSection.svelte'

	import AppTimeline from './AppTimeline.svelte'

	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import JobLoader from '$lib/components/JobLoader.svelte'
	import type { Job } from '$lib/gen'
	import type { JobById } from '../types'
	import { createEventDispatcher, untrack } from 'svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		open?: boolean
		jobs: string[]
		jobsById: Record<string, JobById>
		hasErrors?: boolean
		selectedJobId?: string | undefined
		refreshComponents?: (() => void) | undefined
		errorByComponent?: Record<string, { id?: string; error: string }>
	}

	let {
		open = $bindable(false),
		jobs,
		jobsById,
		hasErrors = false,
		selectedJobId = $bindable(undefined),
		refreshComponents = undefined,
		errorByComponent = {}
	}: Props = $props()

	const dispatch = createEventDispatcher()

	let jobLoader: JobLoader | undefined = $state()
	let job: Job | undefined = $state(undefined)
	let testIsLoading = $state(false)

	let rightColumnSelect: 'timeline' | 'detail' = $state('timeline')

	$effect(() => {
		selectedJobId &&
			!selectedJobId?.includes('Frontend') &&
			untrack(() => selectedJobId && jobLoader?.watchJob(selectedJobId))
	})

	$effect(() => {
		if (selectedJobId?.includes('Frontend') && selectedJobId) {
			job = undefined
		}
	})
</script>

<JobLoader noCode={true} bind:this={jobLoader} bind:isLoading={testIsLoading} bind:job />

{#snippet cardTitle(title: string)}
	<span class="text-emphasis text-xs font-semibold">{title}</span>
{/snippet}

{#snippet resultCard(title: string, result: any, pending: boolean, jobId: string | undefined)}
	<div class="flex flex-col gap-1">
		{@render cardTitle(title)}
		<div class="rounded-md border bg-surface-tertiary p-2 max-h-80 overflow-auto text-xs">
			{#if pending}
				<Loader2 size={14} class="animate-spin" />
			{:else if result !== undefined}
				<DisplayResult workspaceId={$operatingWorkspace} {jobId} {result} growVertical />
			{:else}
				<span class="text-secondary">No result (result is undefined)</span>
			{/if}
		</div>
	</div>
{/snippet}

<Drawer bind:open size="900px">
	<DrawerContent
		noPadding
		title="Debug runs"
		on:close={() => {
			open = false
		}}
		tooltip="Look at latests runs to spot potential bugs."
		documentationLink="https://www.windmill.dev/docs/apps/app_debugging"
	>
		<Splitpanes class="!overflow-visible">
			<Pane size={25}>
				<PanelSection title="Past runs">
					{#if jobs.length > 0}
						<div class="flex gap-1 flex-col-reverse w-full">
							{#each jobs ?? [] as id (id)}
								{@const run = jobsById[id]}
								{#if run}
									<ListRow
										class={selectedJobId == id ? '!bg-surface-accent-selected' : ''}
										onClick={() => {
											selectedJobId = id
											rightColumnSelect = 'detail'
										}}
									>
										{#snippet title()}
											<span class="truncate grow min-w-0 text-left" title={run.job}>
												{truncateRev(run.job, 12)}
											</span>
											{#if run.error}
												<Badge color="red">Failed</Badge>
											{/if}
										{/snippet}
										{#snippet subtitle()}
											{run.error && errorByComponent[run.component]?.id == id
												? `${run.component} · current error`
												: run.component}
										{/snippet}
									</ListRow>
								{/if}
							{/each}
						</div>
					{:else}
						<div class="text-xs text-secondary">No runs yet</div>
					{/if}
				</PanelSection>
			</Pane>
			<Pane size={75}>
				<div class="w-full h-full flex flex-col">
					<div>
						<Tabs bind:selected={rightColumnSelect}>
							<Tab value="timeline" label="Timeline" />
							<Tab value="detail" label="Details" />
						</Tabs>
					</div>
					{#if rightColumnSelect == 'timeline'}
						<div class="p-2 grow overflow-auto">
							<AppTimeline {jobs} {jobsById} />
						</div>
					{:else if rightColumnSelect == 'detail'}
						<div class="grow w-full overflow-auto">
							{#if selectedJobId}
								{#if selectedJobId?.includes('Frontend')}
									{@const jobResult = jobsById[selectedJobId]}
									<div class="flex flex-col gap-6 p-4">
										{#if jobResult?.error !== undefined}
											{@render resultCard(
												'Result',
												{ error: { name: 'Frontend execution error', message: jobResult.error } },
												false,
												undefined
											)}
										{:else}
											{@render resultCard(
												'Result',
												jobResult?.result,
												jobResult === undefined,
												selectedJobId
											)}
										{/if}
										<div class="flex flex-col gap-1">
											{@render cardTitle('Logs')}
											<span class="text-xs text-secondary">
												Frontend scripts run in the browser, so their logs are in the browser
												console.
											</span>
										</div>
									</div>
								{:else}
									<div class="flex flex-col gap-6 p-4">
										{#if job?.['running']}
											<div class="flex justify-end">
												<Button
													variant="default"
													destructive
													unifiedSize="md"
													startIcon={{ icon: Loader2, classes: 'animate-spin' }}
													onClick={() => jobLoader?.cancelJob()}
												>
													Cancel
												</Button>
											</div>
										{/if}
										{#if job?.args}
											<JobArgs
												id={job?.id}
												workspace={job?.workspace_id ?? $operatingWorkspace ?? 'no_w'}
												args={job?.args}
											/>
										{/if}
										{#if job?.raw_code}
											<div class="flex flex-col gap-1">
												{@render cardTitle('Code')}
												<div
													class="rounded-md border bg-surface-tertiary p-2 max-h-40 overflow-auto"
												>
													<HighlightCode language={job?.language} code={job?.raw_code} />
												</div>
											</div>
										{/if}

										{#if job?.job_kind !== 'flow' && !isFlowPreview(job?.job_kind)}
											{@const jobResult = jobsById[selectedJobId]}
											{@const pending = job == undefined || !('result' in job)}
											{@render resultCard('Result', job?.['result'], pending, selectedJobId)}
											{#if jobResult?.transformer}
												{@render resultCard(
													'Transformer result',
													jobResult.transformer,
													pending,
													selectedJobId
												)}
											{/if}
											<div class="flex flex-col gap-1">
												{@render cardTitle('Logs')}
												<div class="rounded-md border bg-surface-tertiary overflow-hidden h-80">
													<LogViewer
														noMaxH
														duration={job?.['duration_ms']}
														jobId={job?.id}
														content={job?.logs}
														isLoading={testIsLoading && job?.['running'] == false}
														tag={job?.tag}
													/>
												</div>
											</div>
										{:else}
											<FlowProgressBar {job} />
											{#if job?.id}
												<FlowStatusViewer
													jobId={job?.id}
													onJobsLoaded={({ job: newJob }) => {
														job = newJob
													}}
												/>
											{:else}
												<Loader2 size={14} class="animate-spin" />
											{/if}
										{/if}
									</div>
								{/if}
							{:else}
								<div class="text-xs p-4 text-secondary">Select a run to see its details</div>
							{/if}
						</div>
					{/if}
				</div>
			</Pane>
		</Splitpanes>
		{#snippet actions()}
			{#if refreshComponents}
				<Button
					unifiedSize="md"
					variant="default"
					startIcon={{ icon: RefreshCw }}
					onClick={() => {
						refreshComponents?.()
					}}
				>
					Refresh app
				</Button>
			{/if}
			<Button
				unifiedSize="md"
				variant="default"
				onClick={() => {
					dispatch('clear')
				}}
			>
				Clear runs
			</Button>
			{#if hasErrors}
				<Button
					unifiedSize="md"
					variant="default"
					startIcon={{ icon: BellOff }}
					onClick={() => dispatch('clearErrors')}
				>
					Clear errors
				</Button>
			{/if}
		{/snippet}
	</DrawerContent>
</Drawer>
