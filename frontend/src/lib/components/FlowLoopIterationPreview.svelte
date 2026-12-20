<script lang="ts">
	import { flushSync, getContext } from 'svelte'
	import { deepEqual } from 'fast-equals'
	import { tabbable } from 'tabbable'
	import { ChevronLeft, Play, RotateCcw, Square } from 'lucide-svelte'
	import { JobService, type FlowModule, type Job } from '$lib/gen'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { sendUserToast } from '$lib/toast'
	import { apiErrorMessage, isObject } from '$lib/utils'
	import { previewOnBehalfOf } from '$lib/utils/previewOnBehalfOf'
	import { Button, Drawer, DrawerContent, Section, Skeleton } from './common'
	import HostWindow from './common/HostWindow.svelte'
	import { getEditorStoragePath } from './editorStoragePathContext'
	import StepIdBadge from './flows/content/StepIdBadge.svelte'
	import FlowProgressBar from './flows/FlowProgressBar.svelte'
	import { getFlowTestSession, withoutInternalArgs } from './flows/testing/flowTestSession.svelte'
	import { runLabel } from './flows/testing/runLabel'
	import StepTestButton from './flows/testing/StepTestButton.svelte'
	import type { FlowEditorContext } from './flows/types'
	import { runFlowPreview } from './flows/utils.svelte'
	import FlowLogViewerWrapper from './FlowLogViewerWrapper.svelte'
	import FlowStatusViewer from './FlowStatusViewer.svelte'
	import type { DurationStatus, GraphModuleState } from './graph'
	import JsonEditor from './JsonEditor.svelte'
	import { useOperatingUser, useOperatingWorkspace } from './operatingWorkspace.svelte'
	import JobDetailHeader from './runs/JobDetailHeader.svelte'
	import RunInputs from './runs/RunInputs.svelte'
	import { jobResultLabel } from './runs/resultLabel'
	import RunResult from './runs/RunResult.svelte'
	import type SimpleEditor from './SimpleEditor.svelte'
	import TextInput from './text_input/TextInput.svelte'

	let { mod }: { mod: FlowModule } = $props()
	const { flowStateStore, flowStore, pathStore, opWorkspace } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const session = getFlowTestSession()
	const storagePath = getEditorStoragePath()
	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const roleCaps = useRoleCapabilities()
	const workspace = $derived(opWorkspace?.() ?? $operatingWorkspace ?? '')
	const whileLoop = $derived(mod.value.type === 'whileloopflow')
	const modules = $derived(
		mod.value.type === 'forloopflow' || mod.value.type === 'whileloopflow' ? mod.value.modules : []
	)

	// A preview contains only the loop body. Its step results must stay out of the parent
	// run's viewer and the draft's expression picker.
	function iterationRun(id: string) {
		const run = $state({
			id,
			job: undefined as Job | undefined,
			steps: {} as Record<string, GraphModuleState>,
			durations: {} as Record<string, DurationStatus>,
			canceling: false
		})
		return run
	}

	let latest = $state<ReturnType<typeof iterationRun>>()
	const history = $derived(
		session?.openIteration?.step === mod.id ? iterationRun(session.openIteration.jobId) : undefined
	)
	let viewer = $state<FlowStatusViewer>()
	let editing = $state(false)
	let inspect = $state(false)
	let starting = $state(false)
	const visible = $derived(editing || !!history)
	const run = $derived(history ?? (editing && !starting ? latest : undefined))
	const job = $derived(run?.job)
	const running = $derived(job ? job.type === 'QueuedJob' : !!run && !history)

	function iterationNumber(iter: unknown) {
		const index = isObject(iter) ? iter.index : undefined
		return Number.isSafeInteger(index) && index >= 0 ? index + 1 : undefined
	}

	let sample = $state<Record<string, any>>({})
	let source = $state('')
	const sampleNumber = $derived(iterationNumber(sample.iter))
	const testedNumber = $derived(iterationNumber(job?.args?.iter))
	let iteration = $state<number>()
	let editor = $state<SimpleEditor>()
	let code = $state('')
	let item = $state<unknown>()
	let error = $state('')
	const index = $derived(
		iteration && Number.isSafeInteger(iteration) && iteration > 0 ? iteration - 1 : undefined
	)
	const iter = $derived({ index, value: whileLoop ? index : item })
	const changed = $derived(
		editing && job?.type === 'CompletedJob' && (!!error || !deepEqual(job.args?.iter, iter))
	)
	const canTest = $derived(
		editing &&
			!history &&
			!inspect &&
			!starting &&
			!running &&
			$roleCaps.run &&
			modules.length > 0 &&
			index !== undefined &&
			(whileLoop || (!error && !!code.trim()))
	)

	function resetSample() {
		iteration = sampleNumber ?? 1
		code = JSON.stringify(sample.iter?.value, null, 2) ?? ''
		editor?.setCode(code)
	}

	function open() {
		if (visible) return
		editing = true
		if (starting || running) return
		latest = undefined
		const selected = session?.moduleStates[mod.id]
		const args = !session
			? flowStateStore.val[mod.id]?.previewArgs
			: selected?.job_id === selected?.selectedForloop
				? selected?.args
				: undefined
		sample = $state.snapshot(withoutInternalArgs(args))
		source = sample.iter && session?.job ? runLabel(session.job) : ''
		resetSample()
	}

	function close() {
		editing = false
		inspect = false
		if (session && history) session.openIteration = undefined
	}

	async function test() {
		// Monaco normally sends the final keystroke after a debounce.
		flushSync(() => editor?.flushPendingChanges())
		if (!canTest || index === undefined) return
		const step = mod.id
		const origin = session?.history
		const input = iter
		starting = true
		try {
			const id = await runFlowPreview(
				{ ...sample, iter: input },
				{ value: { modules }, summary: '', tag: flowStore.val.tag },
				$pathStore || storagePath?.() || '',
				undefined,
				undefined,
				undefined,
				workspace,
				previewOnBehalfOf(
					operatingUser.current,
					flowStore.val.on_behalf_of,
					flowStore.val.on_behalf_of_email
				)
			)
			if (origin && origin !== session?.history) {
				origin.record(id, { step, iteration: { index: input.index } })
				return
			}
			session?.recordIteration(step, id, input.index)
			latest = iterationRun(id)
		} catch (e) {
			sendUserToast('Could not test this iteration', true, undefined, apiErrorMessage(e))
		} finally {
			starting = false
		}
	}

	async function cancel() {
		if (!run || run.canceling || !running) return
		const target = run
		target.canceling = true
		try {
			await JobService.cancelQueuedJob({ workspace, id: target.id, requestBody: {} })
		} catch (e) {
			target.canceling = false
			sendUserToast('Could not cancel this test', true, undefined, apiErrorMessage(e))
		}
	}

	function shortcut(event: KeyboardEvent) {
		if (
			event.defaultPrevented ||
			event.isComposing ||
			event.key !== 'Enter' ||
			!(event.metaKey || event.ctrlKey) ||
			event.altKey ||
			event.shiftKey
		)
			return
		event.preventDefault()
		event.stopImmediatePropagation()
		if (!event.repeat) test()
	}

	function focusDrawer(node: HTMLElement) {
		const previous = document.activeElement
		const frame = requestAnimationFrame(() => node.focus({ preventScroll: true }))
		function cycle(event: KeyboardEvent) {
			if (event.key !== 'Tab' || event.defaultPrevented) return
			const items = tabbable(node)
			const active = document.activeElement
			if (active !== node && active !== (event.shiftKey ? items[0] : items.at(-1))) return
			event.preventDefault()
			const dest = event.shiftKey ? items.at(-1) : items[0]
			dest?.focus()
		}
		node.addEventListener('keydown', cycle)
		return () => {
			cancelAnimationFrame(frame)
			node.removeEventListener('keydown', cycle)
			if (
				previous instanceof HTMLElement &&
				(document.activeElement === document.body || node.contains(document.activeElement))
			) {
				previous.focus({ preventScroll: true })
			}
		}
	}
</script>

<StepTestButton {mod} kind="loop" onTestIteration={open} />

<Drawer bind:open={() => visible, (value) => !value && close()} size={inspect ? '76rem' : '40rem'}>
	{#snippet children({ isTop })}
		{#if isTop && editing && !inspect}
			<HostWindow onkeydowncapture={shortcut} />
		{/if}
		<div
			role="dialog"
			aria-modal="true"
			aria-label="Iteration test"
			tabindex="-1"
			class="h-full"
			{@attach visible ? focusDrawer : undefined}
		>
			<DrawerContent
				title={mod.summary || (whileLoop ? 'While loop' : 'For each item')}
				titleClass="text-sm"
				on:close={close}
			>
				{#snippet titleExtra()}
					<StepIdBadge id={mod.id} maxLength={14} />
				{/snippet}
				{#snippet actions()}
					{#if inspect}
						<Button
							variant="default"
							unifiedSize="sm"
							startIcon={{ icon: ChevronLeft }}
							onClick={() => (inspect = false)}
						>
							Back to iteration
						</Button>
					{/if}
					{#if running && run}
						<Button
							variant="default"
							unifiedSize="sm"
							destructive
							startIcon={{ icon: Square }}
							loading={run.canceling}
							disabled={run.canceling || !$roleCaps.run}
							onClick={cancel}
						>
							{run.canceling ? 'Canceling…' : 'Cancel test'}
						</Button>
					{:else if editing && !inspect}
						<Button
							variant="accent"
							unifiedSize="sm"
							id="flow-editor-test-flow-drawer"
							loading={starting}
							disabled={!canTest}
							startIcon={{ icon: Play }}
							shortCut={{ key: '↵' }}
							onClick={test}
						>
							{starting ? 'Starting…' : 'Test iteration'}
						</Button>
					{/if}
				{/snippet}

				<div class="flex flex-col gap-4 text-xs text-primary" class:h-full={inspect}>
					{#if editing && !inspect}
						<div class="flex flex-col gap-1">
							<div class="flex flex-wrap items-center justify-between gap-1">
								<span class="text-sm font-semibold text-emphasis">
									{#if sampleNumber}
										Sample from iteration {sampleNumber}{source ? ` · Run ${source}` : ''}
									{:else}
										Custom sample
									{/if}
								</span>
								<Button
									variant="subtle"
									unifiedSize="xs"
									startIcon={{ icon: RotateCcw }}
									disabled={starting || running}
									onClick={resetSample}
								>
									Reset
								</Button>
							</div>
							<p class="text-secondary">
								{#if modules.length === 0}
									Add a step inside this loop to test it.
								{:else}
									Run only the steps inside this loop once. Edits here apply to this test.
								{/if}
							</p>
						</div>
						<div class="flex flex-col gap-3">
							<div class="flex flex-col gap-1">
								<span class="font-semibold text-emphasis">Iteration number</span>
								<div class="flex items-center gap-2">
									<div class="w-24 shrink-0">
										<TextInput
											size="sm"
											bind:value={iteration}
											error={index === undefined}
											inputProps={{
												type: 'number',
												min: 1,
												step: 1,
												'aria-label': 'Iteration number',
												disabled: starting || running
											}}
										/>
									</div>
									{#if index !== undefined}
										<div class="flex flex-wrap gap-x-3 font-mono text-2xs text-secondary">
											<span>flow_input.iter.index = {index}</span>
											{#if whileLoop}<span>flow_input.iter.value = {index}</span>{/if}
										</div>
									{:else}
										<span class="text-red-600 dark:text-red-400"
											>Enter a whole number starting at 1.</span
										>
									{/if}
								</div>
							</div>
							{#if !whileLoop}
								<div class="flex flex-col gap-1">
									<div class="flex flex-wrap items-center gap-2">
										<span class="font-semibold text-emphasis">Item (JSON)</span>
										<span class="font-mono text-2xs text-secondary">flow_input.iter.value</span>
									</div>
									<JsonEditor
										bind:code
										bind:value={item}
										bind:error
										bind:editor
										placeholder="Enter a JSON value"
										disabled={starting || running}
									/>
									<span class="text-2xs text-secondary">
										{#if !sampleNumber}
											To reuse an item, choose an iteration in a flow run first.
										{:else}
											Changing the iteration number keeps this item.
										{/if}
									</span>
								</div>
							{/if}
						</div>
					{/if}

					{#if run}
						{#key run.id}
							{#if job}
								<div
									class="flex flex-col gap-2"
									class:border-t={editing && !inspect}
									class:pt-4={editing && !inspect}
								>
									<div class="flex items-center justify-between gap-1">
										<span class="font-semibold text-emphasis">
											{testedNumber ? `Iteration ${testedNumber}` : 'Iteration test'} · {runLabel(
												job
											)}
											{#if changed}<span class="font-normal text-secondary">
													· Inputs changed</span
												>{/if}
										</span>
										{#if !inspect}
											<Button variant="default" unifiedSize="xs" onClick={() => (inspect = true)}
												>Inspect steps</Button
											>
										{/if}
									</div>
									<JobDetailHeader {job} extraCompact />
									{#if running || (job.raw_flow?.modules.length ?? 0) > 1}
										<FlowProgressBar
											{job}
											slim
											textPosition="bottom"
											showStepId
											namedSegments
											stepStates={run.steps}
										/>
									{/if}
								</div>
								{#if !inspect}
									{#if job.type === 'CompletedJob' || job['result_stream']}
										<RunResult
											label={jobResultLabel(job, 'Iteration')}
											workspaceId={workspace}
											result_stream={job['result_stream']}
											jobId={job.id}
											result={'result' in job ? job.result : undefined}
											language={job.language}
											isTest={false}
											compact
										/>
									{/if}
									<Section label="Logs" small compact collapsable initiallyCollapsed={false}>
										<FlowLogViewerWrapper
											{job}
											keptSteps={new Set<string>()}
											localModuleStates={run.steps}
											localDurationStatuses={run.durations}
											workspaceId={workspace}
											render
											onSelectedIteration={async (choice) => viewer?.selectIteration(choice)}
										/>
									</Section>
									<RunInputs scope="Iteration" id={job.id} {workspace} args={job.args} />
								{/if}
							{:else}
								<Skeleton layout={[[2], 1, [6]]} />
							{/if}
							<div class={inspect ? 'flex min-h-0 flex-1 flex-col' : 'hidden'}>
								<FlowStatusViewer
									bind:this={viewer}
									jobId={run.id}
									workspaceId={workspace}
									render={inspect}
									hideFlowResult
									wideResults
									fillHeight
									closableDetails
									streamStepLogs={!inspect && job?.type === 'QueuedJob'}
									bind:job={run.job}
									bind:localModuleStates={run.steps}
									bind:localDurationStatuses={run.durations}
								/>
							</div>
						{/key}
					{/if}
				</div>
			</DrawerContent>
		</div>
	{/snippet}
</Drawer>
