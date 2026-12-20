<!--
@component
Flow details: the flow, the test inputs the next run starts with, then the run on screen as a
whole: how it ended, what it returned, where the time went, its logs.
-->
<script lang="ts">
	import { getContext } from 'svelte'
	import { MediaQuery } from 'svelte/reactivity'
	import { ChevronDown, Pin, Save, Settings, X } from 'lucide-svelte'
	import GfmMarkdown from '$lib/components/GfmMarkdown.svelte'
	import { Alert, Badge, Button, Section, Skeleton } from '$lib/components/common'
	import EditableTextarea from '$lib/components/common/EditableTextarea.svelte'
	import { jobResultLabel } from '$lib/components/runs/resultLabel'
	import RunResult from '$lib/components/runs/RunResult.svelte'
	import FlowLogViewerWrapper from '$lib/components/FlowLogViewerWrapper.svelte'
	import { timelineSteps } from '../../runs/timelineSteps'
	import FlowTimeline from '$lib/components/FlowTimeline.svelte'
	import FlowDraftDetails from './FlowDraftDetails.svelte'
	import RunInputs from '$lib/components/runs/RunInputs.svelte'
	import { inputOrder } from '$lib/components/runs/inputFields'
	import JobDetailHeader from '$lib/components/runs/JobDetailHeader.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import StepIdBadge from '../content/StepIdBadge.svelte'
	import { dfs } from '../dfs'
	import { usedPinnedResult } from '../flowMock'
	import FlowProgressBar from '../FlowProgressBar.svelte'
	import { branchExplanation } from '../flowRunBranches'
	import { collectAllFlowModuleIds, collectFlowNodes } from '../flowTree'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { saveFlowInputs } from './savedInputs.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import {
		groupedFailure,
		iterationForFailure,
		runFailure,
		runDurations,
		type RunFailure
	} from './iterationRun'
	import FailureStep from '../../runs/FailureStep.svelte'
	import { runLabel } from './runLabel'
	import { shorterPreviewEnd, topLevelSteps } from './runsOfFlow'
	import { JobService } from '$lib/gen'
	import { sendUserToast } from '$lib/toast'
	import { apiErrorMessage } from '$lib/utils'

	interface Props {
		noEditor?: boolean
		/** The editor's: the graph, whose pending AI changes the Inputs row reviews. */
		flowModuleSchemaMap?: import('../map/FlowModuleSchemaMap.svelte').default
		/** The editor's: the inputs can be filled but their fields not changed. */
		disabledInputs?: boolean
		/** Opens the Inputs row and brings it into view, as the graph's input node asks. */
		openInputs?: boolean
	}

	let {
		noEditor = false,
		flowModuleSchemaMap,
		disabledInputs = false,
		openInputs = false
	}: Props = $props()

	const session = getFlowTestSession()
	const hover = new MediaQuery('(hover: hover)')
	const changeDetailsId = $props.id()
	let changesPopover: Popover | undefined = $state()
	const { flowStore, selectionManager, customUi, detailPage, initialPathStore } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const role = useRoleCapabilities()

	async function saveRunInputs() {
		const job = session?.job
		const args = await session?.runInputs()
		if (!session?.workspace || !$initialPathStore || !job || !args) return
		const schema = session.inputSchemas.get(job.id) ?? flowStore.val.schema
		await saveFlowInputs(session.workspace, $initialPathStore, args, schema)
	}
	// What a run is compared with: the editor's draft, or on the flow's page its current version.
	const current = detailPage ? 'the current version' : 'your draft'

	// The flow's page renders the description: cut as the editor's field cuts it, after its first
	// paragraph or three lines.
	const description = $derived(flowStore.val.description?.trim() ?? '')
	const firstParagraph = $derived(description.split(/\n\s*\n/)[0])
	let descriptionCollapsed = $state(true)
	let descriptionOverflows = $state(false)
	const descriptionCut = $derived(
		descriptionCollapsed && firstParagraph.length < description.length
	)
	// The flow's page lets any run on screen be cancelled, one opened from Run history included:
	// its Run button stays free for the next run, where the editor's turns into Cancel run.
	let cancellingId = $state<string>()
	async function cancelRun(id: string) {
		cancellingId = id
		try {
			await JobService.cancelQueuedJob({ workspace: session?.workspace ?? '', id, requestBody: {} })
		} catch (e) {
			cancellingId = undefined
			sendUserToast('Could not cancel this run', true, undefined, apiErrorMessage(e))
		}
	}

	function measureDescription(node: HTMLElement) {
		void description
		const observer = new ResizeObserver(() => {
			descriptionOverflows = node.scrollHeight > node.clientHeight + 1
		})
		observer.observe(node)
		return () => observer.disconnect()
	}

	const job = $derived(session?.visibleRunId ? session.job : undefined)
	const through = $derived(job && session?.testedThrough(job.id))
	const end = $derived(
		job &&
			!through &&
			shorterPreviewEnd(job.job_kind, topLevelSteps(job.raw_flow), flowStore.val.value)
	)
	const done = $derived(job?.type === 'CompletedJob')

	const flowStepIds = $derived(new Set(collectAllFlowModuleIds(flowStore.val.value)))
	const failure = $derived(runFailure(job, session?.moduleStates))

	const ranSteps = $derived(
		dfs(job?.raw_flow?.modules ?? [], (module) => module, { skipToolNodes: true })
	)
	// A run opened from Run history is drawn with its own steps, which all have a panel then.
	const viewing = $derived(!!session?.viewing)
	const selectableIds = $derived(viewing ? new Set(ranSteps.map((step) => step.id)) : flowStepIds)
	const returnedPin = $derived(
		ranSteps
			.filter((step) => usedPinnedResult(step.mock, session?.moduleStates[step.id]))
			.map((step) => step.id)
	)

	const edited = $derived.by(() => {
		const steps = session?.editedSteps
		if (!steps) return undefined
		// A step the flow dropped since the run counts as changed.
		const changed = [...steps.changed].filter((id) => flowStepIds.has(id))
		const removed = [...steps.changed].filter((id) => !flowStepIds.has(id))
		const added = [...steps.added]
		if (!changed.length && !removed.length && !added.length && !steps.settings.length) return
		const names = new Map(
			collectFlowNodes(flowStore.val.value).map(({ module }) => [module.id, module.summary])
		)
		const name = (id: string) => names.get(id) || `Step ${id}`
		const previousNames = new Map(ranSteps.map((module) => [module.id, module.summary]))
		return {
			changed,
			settings: steps.settings,
			name,
			removed: removed.map((id) => previousNames.get(id) || `Step ${id}`),
			added: added.map(name)
		}
	})

	const timelineDurations = $derived(
		session ? runDurations(session.durationStatuses, session.keptSteps, session.resumed) : {}
	)

	function inspectTarget(target: RunFailure) {
		const item = session && iterationForFailure(target, job, session.moduleStates)
		if (item) session?.selectIteration(item)
		selectResult(target.id)
	}

	function selectResult(id: string) {
		session?.openRunStep(id, selectionManager)
	}
</script>

{#snippet steps(ids: string[])}
	{#each ids as id (id)}
		{@const name = ranSteps.find((step) => step.id === id)?.summary || id}
		{#if selectableIds.has(id)}
			<Button
				variant="subtle"
				unifiedSize="2xs"
				title="View step result for {name}"
				onClick={() => selectResult(id)}
			>
				<span class="max-w-48 truncate">{name}</span>
			</Button>
		{:else}
			<StepIdBadge {id} />
		{/if}
	{/each}
{/snippet}

{#snippet saveInputs()}
	<Button
		variant="subtle"
		unifiedSize="sm"
		startIcon={{ icon: Save }}
		title="Keep these inputs in the flow's saved inputs"
		onClick={saveRunInputs}>Save inputs</Button
	>
{/snippet}

{#if session}
	<FlowCard {noEditor} title={viewing ? `Flow run ${job ? runLabel(job) : ''}` : 'Flow details'}>
		{#snippet action()}
			{#if !viewing && !detailPage && customUi?.settingsPanel !== false}
				<Button
					variant="subtle"
					unifiedSize="sm"
					iconOnly
					startIcon={{ icon: Settings }}
					title="Flow settings"
					aria-label="Flow settings"
					onClick={() => selectionManager.selectId('settings-metadata', { openPanel: true })}
				/>
			{/if}
		{/snippet}
		{#snippet subtitleContent()}
			<!-- Where the other panels explain themselves: here the flow does, in its own words. -->
			{#if !viewing && detailPage}
				{#if description}
					<div class="flex min-w-0 flex-col items-start">
						<div
							class={['w-full', descriptionCollapsed && 'line-clamp-3']}
							{@attach measureDescription}
						>
							<GfmMarkdown md={descriptionCut ? firstParagraph : description} noPadding />
						</div>
						{#if descriptionCut || descriptionOverflows || !descriptionCollapsed}
							<Button
								variant="subtle"
								unifiedSize="xs"
								btnClasses="px-0.5 font-normal text-secondary"
								onClick={() => (descriptionCollapsed = !descriptionCollapsed)}
							>
								{descriptionCollapsed ? 'Show more' : 'Show less'}
							</Button>
						{/if}
					</div>
				{/if}
			{:else if !viewing}
				<!-- Collapsed past three lines, so a long description leaves the test inputs in view. -->
				<div class="flex min-w-0 flex-col items-start">
					<EditableTextarea
						value={flowStore.val.description ?? ''}
						placeholder="Add a description"
						onSave={(description) => (flowStore.val.description = description)}
						textClass="text-xs leading-snug font-normal {flowStore.val.description?.trim()
							? 'text-secondary'
							: 'text-hint'}"
						inputClass="!text-primary"
						collapsible
					/>
				</div>
			{/if}
		{/snippet}
		<div class="flex flex-col gap-3 px-4 py-2">
			{#if !viewing}
				<FlowDraftDetails {noEditor} {flowModuleSchemaMap} {disabledInputs} {openInputs} />
			{/if}
			{#if job}
				<!-- The run comes last, so the details and the test inputs above it stay in place as
				     runs come and go. -->
				<div class={['flex flex-wrap items-center gap-2', !viewing && 'border-t pt-3']}>
					{#if !viewing}
						<span class="grow text-xs font-medium text-emphasis">Flow run {runLabel(job)}</span>
					{/if}
					{#if through}
						<Badge
							small
							color="indigo"
							title="This test includes only the steps leading up to and including {through}."
						>
							Up to step {through}
						</Badge>
					{:else if end}
						<Badge
							small
							color="indigo"
							title="Step {end} was the last step included in this test. Your draft has more steps."
						>
							Ends at step {end}
						</Badge>
					{/if}
					{#if edited}
						{@const label = end ? 'Steps differ' : 'Flow has changed'}
						<Popover
							bind:this={changesPopover}
							placement="bottom-end"
							openOnHover={hover.current}
							on:click={() => hover.current && changesPopover?.open()}
							onKeyDown={(event) => event.key === 'Tab' && changesPopover?.close()}
							debounceDelay={150}
							disableFocusTrap
							openFocus={null}
							closeFocus={null}
							class="rounded-md focus-visible:ring-2 focus-visible:ring-blue-300"
							triggerAttrs={{ 'aria-label': label, 'aria-describedby': changeDetailsId }}
							contentClasses="overflow-y-auto break-words py-2 px-3 text-xs text-primary"
						>
							{#snippet trigger()}
								<Badge color="orange">{label}</Badge>
							{/snippet}
							{#snippet content()}
								<div id={changeDetailsId} class="flex max-h-64 max-w-sm flex-col gap-2">
									<p class="text-secondary">Changes from this run to {current}</p>
									{#each edited.settings as setting (setting)}
										<p>{setting} changed</p>
									{/each}
									{#each edited.changed as id (id)}
										{@const change = session.changeSinceRun(id)}
										<div>
											<p class="font-medium">{edited.name(id)}</p>
											<p>{change || 'Step changed'}</p>
										</div>
									{/each}
									{#if edited.removed.length > 0}
										<p>Only in this run · {edited.removed.join(', ')}</p>
									{/if}
									{#if edited.added.length > 0}
										<p>
											Only in {current} · {edited.added.join(', ')}
										</p>
									{/if}
								</div>
							{/snippet}
						</Popover>
					{/if}
					{#if detailPage && job.type === 'QueuedJob'}
						<Button
							variant="default"
							destructive
							unifiedSize="sm"
							wrapperClasses="ml-auto"
							loading={cancellingId === job.id}
							disabled={cancellingId === job.id}
							onClick={() => cancelRun(job.id)}
						>
							{cancellingId === job.id ? 'Cancelling…' : 'Cancel run'}
						</Button>
					{:else if detailPage && !viewing}
						<Button
							variant="subtle"
							unifiedSize="sm"
							iconOnly
							startIcon={{ icon: X }}
							title="Close this run"
							aria-label="Close this run"
							onClick={() => session.closeRun()}
						/>
					{/if}
				</div>
				<JobDetailHeader
					{job}
					extraCompact
					stepWaiting={session.waitingNested ? 'suspended' : undefined}
				/>

				<div class="flex flex-col gap-1">
					<FlowProgressBar
						{job}
						slim
						quiet
						textPosition="bottom"
						showStepId
						namedSegments
						stepStates={session.moduleStates}
						waitingNested={session.waitingNested}
					>
						{#snippet barAction()}
							<Button
								variant="subtle"
								unifiedSize="sm"
								wrapperClasses="-my-1"
								aria-expanded={session.runStepsOpen}
								endIcon={{
									icon: ChevronDown,
									classes: session.runStepsOpen
										? 'rotate-180 transition-transform'
										: 'transition-transform'
								}}
								onClick={() => (session.runStepsOpen = !session.runStepsOpen)}
							>
								{session.runStepsOpen ? 'Hide steps' : 'Show steps'}
							</Button>
						{/snippet}
						{#snippet branchOutcome(id, name)}
							{@const decision = (
								viewing ? (job.raw_flow?.modules ?? []) : flowStore.val.value.modules
							).find((m) => m.id === id)}
							{@const explanation =
								!session.keptSteps.has(id) &&
								branchExplanation(job, id, session.inputSchemas.get(job.id))}
							{#if decision?.value.type === 'branchone'}
								<Button
									variant="subtle"
									unifiedSize="2xs"
									wrapperClasses="min-w-0 max-w-full"
									btnClasses="h-auto min-h-5 px-0.5 text-left text-inherit"
									title={viewing ? 'Open this step as it ran' : 'Open the condition in the draft'}
									onClick={() => {
										if (viewing) return selectResult(id)
										session.tab = 'inputs'
										selectionManager.selectId(id, { openPanel: true })
									}}
								>
									<span class="min-w-0 break-words underline">{name}</span>
								</Button>
							{:else}
								<span class="min-w-0 break-words">{name}</span>
							{/if}
							{#if explanation}
								<span>({explanation})</span>
							{/if}
						{/snippet}
						{#snippet errorAction()}
							{#if failure}
								<FailureStep
									{failure}
									onInspect={selectableIds.has(failure.id)
										? () => inspectTarget(failure)
										: undefined}
								/>
							{/if}
						{/snippet}
					</FlowProgressBar>
					{#if session.runStepsOpen}
						{#key job.id}
							<FlowTimeline
								compact
								flowModules={timelineSteps(job?.raw_flow?.modules ?? [])}
								localModuleStates={session.moduleStates}
								durationStatuses={timelineDurations}
								keptSteps={session.keptSteps}
								resumed={session.resumed}
								flowDone={done}
								onSelectedIteration={session.selectIteration}
								onSelectStep={selectResult}
								canSelectStep={(id) => selectableIds.has(id)}
							/>
						{/key}
					{/if}
				</div>

				{#if session.startedAtStep}
					{@const resumed = session.resumed}
					{@const units = resumed?.unit === 'branch' ? 'branches' : 'iterations'}
					{@const source = session.sourceRun?.label
						? `run ${session.sourceRun.label}`
						: 'an earlier run'}
					<Alert type="info" size="xs" title="">
						<div class="flex flex-wrap items-center gap-x-1 gap-y-0.5">
							{#if resumed && !resumed.parallel}
								<span class="break-words min-w-0">
									Resumed at {resumed.label
										? `${resumed.label} (${resumed.unit} ${resumed.index + 1})`
										: `${resumed.unit} ${resumed.index + 1}`} in step
								</span>
								{@render steps([resumed.id])}
								<span
									>· {resumed.index === 1 ? `${resumed.unit} 1` : `${units} 1–${resumed.index}`} kept
									from {source}.</span
								>
							{:else if resumed}
								<span>Retried failed {units} of step</span>
								{@render steps([resumed.id])}
								<span>· successful {units} kept from {source}.</span>
							{:else}
								<span>Started at step</span>
								{@render steps([session.startedAtStep])}
								<span>Earlier steps kept their results from {source}.</span>
							{/if}
						</div>
					</Alert>
				{/if}
				{#if returnedPin.length > 0}
					<div class="flex flex-wrap items-center gap-1 text-xs text-secondary">
						<Pin size={14} class="shrink-0" />
						<span
							>{returnedPin.length === 1
								? 'Used the pinned result for'
								: 'Used pinned results for'}</span
						>
						{@render steps(returnedPin)}
					</div>
				{/if}

				<!-- The result, logs and inputs below are drawn as a step's are (StepResultBlock): only the
				     panel's header tells a flow run from a step. -->
				{#if job.type === 'CompletedJob' || job['result_stream']}
					<RunResult
						label={jobResultLabel(job, through || end ? 'Partial flow' : 'Flow')}
						failure={groupedFailure(job, failure, (id) => selectableIds.has(id))}
						onInspectFailure={inspectTarget}
						workspaceId={job.workspace_id}
						result_stream={job['result_stream']}
						jobId={job.id}
						result={'result' in job ? job.result : undefined}
						language={job.language}
						isTest={false}
						compact
					/>
				{/if}

				<Section
					label="Logs"
					small
					compact
					collapsable
					headerClass="font-normal text-secondary"
					bind:collapsed={session.runLogsCollapsed}
				>
					<FlowLogViewerWrapper
						{job}
						keptSteps={session.keptSteps}
						localModuleStates={session.moduleStates}
						localDurationStatuses={timelineDurations}
						workspaceId={job.workspace_id}
						render
						onSelectedIteration={async (choice) => session.selectIteration(choice)}
					/>
				</Section>

				<!-- Inputs equal to the test inputs above are not repeated. A viewed run has none above. -->
				{#if (viewing || !session.formMatchesRun) && (session.hasInputs || Object.keys(job.args ?? {}).length)}
					<RunInputs
						scope="Flow"
						id={job.id}
						workspace={job.workspace_id}
						args={job.args}
						schema={session.inputSchemas.get(job.id)}
						fallbackOrder={inputOrder(flowStore.val.schema)}
						source={job}
						compact
						headerAction={$initialPathStore && $role.run ? saveInputs : undefined}
					/>
				{/if}
			{:else if session.visibleRunId}
				<Skeleton layout={[[2], 1, [6], 1, [6]]} />
			{/if}
		</div>
	</FlowCard>
{/if}
