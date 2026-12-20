<!--
@component
What a step returned: its pin, then its one result, from its newest test alone or else from the
flow run its results come from. A flow run starting clears the tests, so the two never compete.
-->
<script module lang="ts">
	import type { GraphModuleState } from '$lib/components/graph'
	import type { ModuleTestState } from '$lib/components/modulesTest.svelte'

	export type StepResultMark = {
		from: 'test' | 'run'
		status: 'success' | 'failure' | 'running' | 'waiting' | 'canceled'
	}

	/** The newest result on screen for a step: its own test when it has one, else the run's. */
	export function newestStepResult(
		test: ModuleTestState | undefined,
		ran: GraphModuleState | undefined
	): StepResultMark | undefined {
		if (test?.loading) return { from: 'test', status: 'running' }
		const tested = test?.testJob
		if (tested?.type === 'CompletedJob') {
			if (tested.canceled) return { from: 'test', status: 'canceled' }
			return { from: 'test', status: tested.success ? 'success' : 'failure' }
		}
		if (!ran || ran.skipped) return undefined
		switch (ran.type) {
			case 'Success':
				return { from: 'run', status: 'success' }
			case 'Failure':
				return { from: 'run', status: 'failure' }
			case 'InProgress':
				return { from: 'run', status: 'running' }
			case 'WaitingForEvents':
			case 'WaitingForExecutor':
				return { from: 'run', status: 'waiting' }
			default:
				return undefined
		}
	}
</script>

<script lang="ts">
	import { deepEqual } from 'fast-equals'
	import { getContext, type Snippet } from 'svelte'
	import { History, Pin, Play } from 'lucide-svelte'
	import type { FlowModule } from '$lib/gen'
	import { getModifierKey } from '$lib/utils'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { Alert, Badge, Button, EmptyState } from '$lib/components/common'
	import Section from '$lib/components/Section.svelte'
	import { FLOW_OVERVIEW_ID } from '$lib/components/graph/selectionUtils.svelte'
	import { whyStepDidNotRun } from './stepRunReason'
	import { nextMock } from '../flowMock'
	import OutputPickerInner from '../propPicker/OutputPickerInner.svelte'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import { runLabel } from './runLabel'
	import {
		stepRunNote,
		stepRunPhase,
		stepRunTag,
		type StepInputChange,
		type StepPanelKind
	} from './stepInputValues.svelte'
	import StepResultBlock from './StepResultBlock.svelte'
	import { findModuleInFlow } from '../flowTree'
	import StepGroupResult from './StepGroupResult.svelte'
	import EarlierStepResults from './EarlierStepResults.svelte'
	import { inputOrder } from '$lib/components/runs/inputFields'

	type Mock = { enabled: boolean; return_value?: unknown; preview_only?: boolean }

	interface Props {
		/** The open step. */
		mod: FlowModule
		/** Its state in the run on screen. */
		ran: GraphModuleState | undefined
		kind?: StepPanelKind
		/** The nearest loop around the step: the run shows one of its iterations. */
		loopId?: string
		workspace: string | undefined
		/** A result of this step cannot stand in for it: the preprocessor, the error handler. */
		disablePin?: boolean
		/** The user may test the step alone. */
		canTest?: boolean
		inputChange?: StepInputChange
		onEditInputs?: () => void
		/** The job of the agent's last call of this tool in the run on screen, for a call whose
		 * state the run does not hold. */
		callJobId?: string
		onUpdateMock?: (mock: Mock) => void
		inspection?: boolean
		copilotFix?: Snippet<[{ jobId: string | undefined; result: unknown }]>
	}

	let {
		mod,
		ran,
		kind = 'step',
		loopId,
		workspace,
		inspection = false,
		disablePin = inspection,
		canTest = true,
		inputChange,
		onEditInputs,
		callJobId,
		onUpdateMock,
		copilotFix
	}: Props = $props()

	const { modulesTestStates, flowStore, flowStateStore, selectionManager } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const session = getFlowTestSession()
	const roleCaps = useRoleCapabilities()
	const fallbackOrder = $derived(inputOrder(flowStateStore.val[mod.id]?.schema))

	let test = $derived(modulesTestStates?.states[mod.id])
	let testJob = $derived(test?.testJob)
	let tested = $derived(!test?.loading && testJob?.type === 'CompletedJob' ? testJob : undefined)
	const testStatus = $derived.by<GraphModuleState['type'] | 'Canceled'>(() => {
		if (test?.loading || !tested) return 'InProgress'
		if (tested.canceled) return 'Canceled'
		return tested.success ? 'Success' : 'Failure'
	})
	let phase = $derived(stepRunPhase(session, mod.id, ran))
	let runHasOutput = $derived(
		ran != undefined && (phase === 'ran' || phase === 'too-large' || phase === 'returned-pin')
	)
	const group = $derived(inspection && runHasOutput && phase !== 'returned-pin' && ran?.flow_jobs)
	// A test still running while a flow run goes on is the newer of the two, as on the graph. A run
	// opened from Run history shows only what that run did.
	let testShown = $derived(!session?.viewing && Boolean(test && (test.loading || testJob)))
	const samePin = $derived(
		!inspection &&
			!!onUpdateMock &&
			mod.mock?.enabled &&
			phase === 'returned-pin' &&
			ran?.type === 'Success' &&
			deepEqual(mod.mock.return_value, ran.result)
	)
	let runCollapsed = $derived(!!samePin)

	let runShown = $derived(!testShown && phase !== 'no-session' && phase !== 'no-run')
	let runTag = $derived(stepRunTag(session, loopId))
	const resultsRun = $derived(session?.resultsRun)
	const kept = $derived(Boolean(session?.keptSteps.has(mod.id) && ran?.job_id))
	const failure = $derived.by(() => {
		if (!loopId || !session) return
		const loop = session.moduleStates[loopId]
		if (!loop?.flow_jobs?.length) return
		const selected =
			loop.selectedForloopIndex === -1 ? loop.flow_jobs.length - 1 : loop.selectedForloopIndex
		if (selected != null && loop.flow_jobs_success?.[selected] === false) return
		const index = loop.flow_jobs_success?.indexOf(false)
		if (index == null || index < 0 || !loop.flow_jobs[index]) return
		return { moduleId: loopId, index, id: loop.flow_jobs[index], manuallySet: true as const }
	})
	// A call the run holds no state for still has a job to open.
	let unreadCall = $derived(!ran && kind === 'tool' ? callJobId : undefined)
	// A step waiting for events carries the job of the step that suspended the flow: its
	// inputs are that step's, not the ones this step will receive.
	let notStarted = $derived(ran?.type === 'WaitingForEvents')
	let pinned = $derived(Boolean(mod.mock?.enabled))
	let historyOpen = $state(false)

	function scrollToTest(node: HTMLElement) {
		if (tested) node.scrollTop = 0
	}

	let runNote = $derived.by((): string | undefined => {
		if (phase === 'loading') return 'Loading the run.'
		if (unreadCall) return 'The agent called this tool in this run. Open the call to read it.'
		if (phase === 'did-not-run' && kind === 'step' && session?.job?.type === 'CompletedJob') {
			const job = session.job
			const through = session.testedThrough(job.id)
			const reason = whyStepDidNotRun(mod.id, job, session.moduleStates, through)
			if (reason) return reason
		}
		if (ran?.type === 'WaitingForEvents') return 'The flow waits for an approval before this step.'
		return stepRunNote(phase, kind)
	})

	let noun = $derived(kind === 'tool' ? 'tool' : 'step')
	let emptyDescription = $derived.by(() => {
		if (!$roleCaps.run) return 'Your role cannot run steps in this workspace.'
		if (!canTest) return 'Test the flow. The result shows here.'
		const button = `${kind === 'tool' ? 'Test tool' : 'Test step'} (${getModifierKey()}↵)`
		return session
			? `Test the flow, or this ${noun} alone with ${button}. The result shows here.`
			: `Test this ${noun} with ${button}. The result shows here.`
	})

	function pin(result: unknown) {
		logFeatureUsage('flow_step', 'pinned', { key: 'on' })
		onUpdateMock?.({ enabled: true, return_value: structuredClone($state.snapshot(result)) })
	}
</script>

{#snippet editInputs()}
	{#if onEditInputs}
		<Button
			variant="default"
			unifiedSize="xs"
			title="Open Inputs to change the source or override a value for the next test"
			onClick={onEditInputs}
		>
			Edit {noun} inputs
		</Button>
	{/if}
{/snippet}

{#snippet historyButton(compact = false)}
	{#if workspace && ['rawscript', 'script', 'flow'].includes(mod.value.type)}
		<Button
			variant="subtle"
			unifiedSize="xs"
			startIcon={{ icon: History }}
			iconOnly={compact}
			btnClasses={compact ? 'min-h-6 min-w-6' : undefined}
			aria-label="Earlier results for this {noun}"
			title="Earlier results for this {noun}"
			onClick={() => (historyOpen = true)}
		>
			Earlier results
		</Button>
	{/if}
{/snippet}

{#if historyOpen && workspace}
	{#key mod.id}
		<EarlierStepResults
			tool={kind === 'tool'}
			bind:open={historyOpen}
			{mod}
			{workspace}
			current={[tested?.id, ran?.job_id]}
		/>
	{/key}
{/if}

{#snippet pinButton(result: unknown)}
	{@const testsOnly = nextMock<Mock>(mod.mock, { enabled: true }).preview_only}
	<Button
		variant="default"
		unifiedSize="xs"
		startIcon={{ icon: Pin }}
		title={testsOnly
			? 'Use this result in flow tests without running the step'
			: 'Use this result in every run, including deployed runs, without running the step'}
		onClick={() => pin(result)}
	>
		{testsOnly ? (pinned ? 'Replace pin' : 'Pin') : 'Pin for all runs'}
	</Button>
{/snippet}

<!-- Once, after a click on the graph opened the step on this result. `opacity-0` at rest: the
     keyframes carry no fill mode, so the overlay would come back at full strength at the end. -->
{#snippet pulse()}
	{#if session?.resultPulse?.id === mod.id}
		{#key session.resultPulse.count}
			<span
				aria-hidden="true"
				onanimationend={() => (session.resultPulse = undefined)}
				class="pointer-events-none absolute -inset-1 z-10 rounded-lg bg-blue-500/10 opacity-0 ring-2 ring-inset ring-blue-500/60 motion-safe:animate-[fade-out_1.2s_ease-in-out_0.15s]"
			></span>
		{/key}
	{/if}
{/snippet}

<div
	class={inspection ? 'flex flex-col' : 'flex h-full flex-col overflow-auto p-4'}
	data-step-result={inspection ? undefined : mod.id}
	{@attach scrollToTest}
>
	{#if !inspection && pinned && onUpdateMock}
		<div class="mb-4 border-b border-border-light pb-4">
			<Section
				small
				compact
				label={kind === 'tool' ? 'Pinned tool result' : 'Pinned step result'}
				description={mod.mock?.preview_only
					? undefined
					: `Deployed runs also return this value without running the ${noun}.`}
			>
				<div class="h-48">
					<OutputPickerInner moduleId="" mock={mod.mock} {onUpdateMock} fullResult disableHistory />
				</div>
			</Section>
		</div>
	{/if}

	{#if test && testShown}
		<div class="relative">
			{@render pulse()}
			<StepResultBlock
				tool={kind === 'tool'}
				label={testJob?.job_kind === 'flow' ? 'Subflow run' : 'From step test'}
				status={{ type: testStatus }}
				durationMs={tested?.duration_ms}
				jobId={testJob?.id || undefined}
				{workspace}
				args={testJob?.args}
				source={testJob}
				{fallbackOrder}
				schema={testJob && session?.inputSchemas.get(testJob.id)}
				showArgs={Boolean(testJob?.id)}
				output={{
					result: tested?.result,
					resultStream: testJob?.['result_stream'],
					logs: testJob?.logs,
					tag: testJob?.tag,
					loading: test.loading,
					waitingForExecutor: test.loading && testJob?.['running'] === false
				}}
				{copilotFix}
			>
				{#snippet head()}
					{#if testJob?.started_at || testJob?.created_at}
						<span class="text-xs font-normal text-primary">{runLabel(testJob)}</span>
					{/if}
				{/snippet}
				{#snippet marks()}
					{#if tested && session?.stepChangedSinceTest(mod, tested.id)}
						<Badge small color="gray">Edited since this test</Badge>
					{/if}
				{/snippet}
				{#snippet actions()}
					{#if !inspection}
						{#if tested && !inputChange}
							{@render editInputs()}
						{/if}
						{@render historyButton(true)}
						{#if tested?.success && !tested.canceled && !disablePin}
							{@render pinButton(tested.result)}
						{/if}
					{/if}
				{/snippet}
				{#if inputChange}
					<div
						class="flex flex-wrap items-center justify-between gap-2 rounded-md bg-surface-secondary p-2 text-xs text-primary"
					>
						<span class="min-w-0 [overflow-wrap:anywhere]">
							{#if inputChange === 'multiple'}
								Inputs have changed since this test
							{:else}
								Tested with <strong>{inputChange.name} {inputChange.tested}</strong>
								· {inputChange.override ? 'Current override' : 'Current source'}
								<strong>{inputChange.current}</strong>
							{/if}
						</span>
						{@render editInputs()}
					</div>
				{/if}
				{#if mod.suspend}
					<Alert type="info" size="xs" title="Tested alone, this step asks nobody">
						It returns what it would send. Approvals are asked in a run of the flow.
					</Alert>
				{/if}
				{#if flowStore.val.value.same_worker}
					<p class="text-xs text-secondary">
						The <code>./shared</code> folder is not passed to a step tested alone.
					</p>
				{/if}
			</StepResultBlock>
		</div>
	{/if}

	{#if runShown}
		<div class="relative">
			{#if !(test && testShown)}{@render pulse()}{/if}
			<StepResultBlock
				tool={kind === 'tool'}
				label={runTag?.iteration ?? 'From flow run'}
				collapsed={!inspection && runCollapsed}
				onCollapse={samePin ? (folded) => (runCollapsed = folded) : undefined}
				status={(runHasOutput || phase === 'skipped') &&
				!((kept || phase === 'returned-pin') && ran?.type === 'Success')
					? ran
					: undefined}
				durationMs={runHasOutput && !group && !kept && phase !== 'returned-pin'
					? ran?.duration_ms
					: undefined}
				jobId={group || notStarted ? undefined : (ran?.job_id ?? unreadCall)}
				{workspace}
				note={runNote}
				args={notStarted ? undefined : ran?.args}
				source={ran}
				{fallbackOrder}
				schema={resultsRun ? session?.stepSchemas.get(resultsRun.id)?.[mod.id] : undefined}
				showArgs={phase !== 'returned-pin' && !notStarted}
				output={runHasOutput && ran && !group
					? {
							result: ran.result,
							logs: ran.logs,
							tag: ran.tag,
							loading: ran.type === 'InProgress' || ran.type === 'WaitingForExecutor',
							waitingForExecutor: ran.type === 'WaitingForExecutor'
						}
					: undefined}
				{copilotFix}
			>
				{#if group && ran}
					{@const recordedStep =
						resultsRun?.raw_flow && findModuleInFlow(resultsRun.raw_flow, mod.id)}
					{#if recordedStep}
						<StepGroupResult state={ran} step={recordedStep} job={resultsRun} {workspace} />
					{:else}
						<span class="text-xs text-secondary">No combined result available.</span>
					{/if}
				{/if}
				{#snippet head()}
					{#if kept}
						<Badge
							small
							color="gray"
							title="This step kept its earlier result without running again."
						>
							Kept{session?.sourceRun?.label ? ` from ${session.sourceRun.label}` : ''}
						</Badge>
					{:else if runTag?.iteration && resultsRun}
						<span class="text-xs font-normal text-primary" title={runTag.title}
							>{runLabel(resultsRun)}</span
						>
					{:else if runTag}
						<span class="font-normal text-primary" title={runTag.title}>{runTag.label}</span>
					{/if}
				{/snippet}
				{#snippet marks()}
					{#if !inspection && failure}
						<Button
							variant="subtle"
							unifiedSize="xs"
							onClick={() => failure && session?.selectIteration(failure)}
						>
							Show failed iteration {failure.index + 1}
						</Button>
					{/if}
					{#if !inspection && notStarted}
						<Button
							variant="subtle"
							unifiedSize="xs"
							onClick={() => selectionManager.selectId(FLOW_OVERVIEW_ID, { openPanel: true })}
						>
							Show the approval
						</Button>
					{/if}
					{#if phase === 'returned-pin'}
						<Badge icon={{ icon: Pin }} title="This step used a pinned result and did not run."
							>{samePin ? 'Used this pin' : 'Pinned result'}</Badge
						>
					{/if}
					{#if phase === 'added'}
						<Badge color="gray">Not in this run</Badge>
					{:else if session?.editedSteps?.changed.has(mod.id)}
						<Badge small color="gray" title="This run used the previous version of this step.">
							Edited since this run
						</Badge>
					{/if}
				{/snippet}
				{#snippet actions()}
					{#if !inspection}{@render historyButton(true)}{/if}
					{#if ran?.type === 'Success' && (phase === 'ran' || phase === 'too-large') && !disablePin}
						{@render pinButton(ran.result)}
					{/if}
				{/snippet}
			</StepResultBlock>
		</div>
	{/if}

	{#if !pinned && !testShown && !runShown}
		<EmptyState
			icon={Play}
			title={kind === 'tool' ? 'No tool result yet' : 'No step result yet'}
			description={emptyDescription}
		/>
	{/if}
	{#if !testShown && !runShown}
		<div class="flex justify-center">{@render historyButton()}</div>
	{/if}
</div>
