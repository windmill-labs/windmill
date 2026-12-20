<script lang="ts">
	import { getContext, onDestroy, tick } from 'svelte'
	import { resource } from 'runed'
	import {
		ArrowUpRight,
		History,
		ListFilter,
		Loader2,
		PanelRightClose,
		PanelRightOpen,
		RefreshCw
	} from 'lucide-svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import { Badge, Button, ListRow, Skeleton } from '$lib/components/common'
	import { FLOW_OVERVIEW_ID } from '$lib/components/graph/selectionUtils.svelte'
	import Portal from '$lib/components/Portal.svelte'
	import { pointerDownOutside } from '$lib/utils'
	import { isSuspended } from '$lib/components/agentRequest'
	import JobStatusIcon from '$lib/components/runs/JobStatusIcon.svelte'
	import type { Job } from '$lib/gen'
	import { formatAutoDuration } from '$lib/components/runs/durationAxis'
	import type { FlowEditorContext } from '../types'
	import { getFlowTestSession } from './flowTestSession.svelte'
	import type { PreviewHistory } from './previewHistory'
	import { historyOutcome, listedRuns, type RunDetail } from './listedRuns.svelte'
	import { runKind, runLabel, runTitle, summarizeInputs } from './runLabel'
	import TestRunBadge from '$lib/components/runs/TestRunBadge.svelte'
	import {
		previewStep,
		runOfFlowTest,
		scriptSteps,
		shorterPreviewEnd,
		singleAiStep,
		topLevelSteps,
		type RunSteps
	} from './runsOfFlow'
	import { collectFlowNodes } from '../flowTree'
	import { stepRevision } from '$lib/components/graph/flowRunEditedSteps'

	let {
		historyPane,
		triggerHost,
		overlayHost,
		compact = false,
		onTogglePanel,
		onPickInputs,
		onLoaded
	}: {
		compact?: boolean
		historyPane?: HTMLDivElement
		triggerHost?: HTMLDivElement
		/** Where the list slides in from the right edge while it is not kept open: a layer over the
		 * part of the page it may cover, the full height of the docked pane. */
		overlayHost?: HTMLElement
		onTogglePanel?: () => void
		onPickInputs?: (args: Record<string, any> | undefined) => void
		/** Told how many runs each load of the list found. */
		onLoaded?: (count: number) => void
	} = $props()
	let width = $state(0)

	let overlayOpen = $state(false)
	let historyTrigger = $state<HTMLButtonElement | HTMLAnchorElement>()
	let overlayCard = $state<HTMLDivElement>()

	async function openOverlay() {
		search = ''
		overlayOpen = true
		await tick()
		overlayCard?.focus({ preventScroll: true })
	}

	function closeOverlay({ refocus = false } = {}) {
		if (!overlayOpen) return
		overlayOpen = false
		if (refocus) historyTrigger?.focus()
	}

	const session = getFlowTestSession()
	const { selectionManager, flowStore, pathStore, overview, detailPage, opWorkspace } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const historyScope = $derived(session?.history)
	const listed = $derived(session ? listedRuns(session) : undefined)
	let picked = $state<string>()

	const PAGE = 20
	const POLL_MS = 5000
	const searchPath = $derived(
		!onPickInputs &&
			!overview?.deployed() &&
			historyScope?.origin &&
			$pathStore &&
			$pathStore !== historyScope.origin &&
			!$pathStore.includes(',')
			? $pathStore
			: undefined
	)
	let searchLimit = $state(PAGE)

	type Row = {
		job: Job
		inputs?: string
		args?: Record<string, any>
		outcome?: string
		different?: boolean
		steps?: RunSteps
		startedAtStep: string | undefined
		continuesRun: string | undefined
		/** Set for a test of one step alone: the step. */
		step?: string
	}

	type Loaded = {
		scope?: PreviewHistory
		loaded: { job: Job; detail?: RunDetail }[]
		more: boolean
	}

	const flowSteps = $derived(
		new Map(collectFlowNodes(flowStore.val.value).map(({ module }) => [module.id, module]))
	)
	const scripts = $derived(scriptSteps(flowSteps.values()))
	const scriptPaths = $derived([...scripts.keys()].join(','))
	let limit = $state(PAGE)
	let refreshing = $state(false)
	let loadingMore = $state(false)

	// `resource` runs a fetch's cleanup when the next fetch starts, never on destroy: a load
	// that ends after the column is gone must not start the poll again.
	let poll: ReturnType<typeof setTimeout> | undefined
	let destroyed = false
	onDestroy(() => {
		destroyed = true
		clearTimeout(poll)
	})

	const runs = resource(
		() => ({ scriptPaths, listed, version: session?.runsVersion }),
		async ({ scriptPaths, listed }, _previous, { signal }): Promise<Loaded> => {
			clearTimeout(poll)
			if (!listed) return { loaded: [], more: false }
			const result = await listed.load(scriptPaths, limit, !!onPickInputs)
			if (listed.scope === session?.history) {
				await session.restoreInputSchemas(result.loaded.map(({ job }) => job.id))
			}
			// A later refresh or a workspace switch supersedes this request.
			if (signal.aborted || destroyed) throw new DOMException('Superseded', 'AbortError')
			if (result.loaded.some(({ job }) => job.type === 'QueuedJob')) {
				poll = setTimeout(() => runs.refetch(), POLL_MS)
			}
			onLoaded?.(result.loaded.length)
			return result
		},
		{ debounce: 300 }
	)

	const isRunOfFlow = $derived(runOfFlowTest(flowStore.val.value))
	const revision = $derived(stepRevision(flowStore.val.value))

	function stepName(id: string): string {
		const summary = flowSteps.get(id)?.summary
		return summary ? `${id} · ${summary}` : id
	}

	const rows = $derived.by((): Row[] => {
		if (!historyScope || runs.current?.scope !== historyScope) return []
		const loaded = runs.current.loaded
		// The run on screen is followed live: its row does not wait for the list's next load.
		const onScreen = session?.job
		const currentOutcome = historyOutcome(onScreen)
		const result = loaded.flatMap(({ job, detail }): Row[] => {
			const recorded = historyScope.test(job.id)
			let step = recorded?.step
			if (!recorded && job.job_kind === 'preview') {
				step = previewStep(historyScope.origin, job, scripts)
				if (!step) return []
			} else if (
				!recorded &&
				!session?.testedThrough(job.id) &&
				!isRunOfFlow(job.job_kind, detail?.steps)
			) {
				step = singleAiStep(detail?.steps)
				if (!step) return []
			}
			if (onPickInputs && step) return []
			return [
				{
					job: onScreen?.id === job.id ? onScreen : job,
					outcome: onScreen?.id === job.id ? currentOutcome : detail?.outcome,
					different: !!detail?.revision && !!revision && detail.revision !== revision,
					steps: detail?.steps,
					args: detail?.args,
					inputs: detail
						? summarizeInputs(detail.args, session?.inputSchemas.get(job.id))
						: 'Inputs unavailable',
					startedAtStep: detail?.startedAtStep,
					continuesRun: detail?.continuesRun,
					step
				}
			]
		})
		if (onScreen && !loaded.some(({ job }) => job.id === onScreen.id)) {
			result.unshift({
				job: onScreen,
				outcome: currentOutcome,
				args: onScreen.args,
				inputs: summarizeInputs(onScreen.args, session?.inputSchemas.get(onScreen.id)),
				startedAtStep: session?.startedAtStep,
				continuesRun: session?.continuesRun
			})
		}
		return result
	})

	const filter = $derived(onPickInputs ? 'all' : (session?.runsFilter ?? 'all'))
	const filterOptions = [
		{ value: 'all', label: 'All runs' },
		{ value: 'flow-test', label: 'Flow tests' },
		{ value: 'step-test', label: 'Step tests' },
		{ value: 'deployed', label: 'Deployed runs' }
	] as const
	const filterLabel = $derived(filterOptions.find((o) => o.value === filter)?.label)
	const filterItems = $derived(
		filterOptions.map(({ value, label }) => ({
			displayName: label,
			selected: filter === value,
			action: () => {
				if (session) session.runsFilter = value
			}
		}))
	)
	function matchesFilter(job: Job, step: boolean) {
		if (filter === 'all') return true
		if (filter === 'step-test') return step
		return !step && runKind(job) === (filter === 'flow-test' ? 'test' : 'deployed')
	}
	let search = $state('')
	const query = $derived(search.trim().toLowerCase())
	const shownRows = $derived(
		rows.filter(({ job, step, inputs, outcome }) => {
			if (!matchesFilter(job, step !== undefined)) return false
			if (!query) return true
			// Use the same summaries as the rows. Searching raw arguments could disclose masked values.
			const state =
				job.type === 'CompletedJob' && job.success && !job.canceled
					? 'Succeeded'
					: progress(job, session?.job?.id === job.id && session.waitingNested)
			return [
				runLabel(job),
				state,
				step === undefined ? inputs : session?.stepTests.get(job.id)?.inputs,
				step === undefined ? outcome : stepName(step)
			].some((text) => text?.toLowerCase().includes(query))
		})
	)

	// A run just started is on screen before its job is loaded and before the list holds it.
	const starting = $derived(
		session?.runId !== undefined &&
			session.job === undefined &&
			!(runs.current?.loaded ?? []).some(({ job }) => job.id === session.runId)
	)

	const selectedTest = $derived(
		session?.openIteration?.jobId ??
			session?.visibleStepTest(selectionManager.getSelectedId())?.testJob?.id
	)

	function revealSelected(node: HTMLElement) {
		const frame = requestAnimationFrame(() =>
			node.closest('button')?.scrollIntoView({ block: 'nearest' })
		)
		return () => cancelAnimationFrame(frame)
	}

	function choose(job: Job, step?: string, args?: Record<string, any>) {
		if (!session) return
		if (onPickInputs) {
			picked = picked === job.id ? undefined : job.id
			onPickInputs(picked ? args : undefined)
			return
		}
		closeOverlay()
		if (step !== undefined) {
			selectionManager.selectId(step, { openPanel: true })
			// A step test leaves a viewed run itself, once loaded: leaving first would remount the
			// run's viewer, which empties the steps' results before the test closes the run.
			if (session.history.test(job.id)?.iteration) {
				session.stopViewing()
				session.showIteration(step, job.id)
			} else session.openStepTest(step, job.id)
		} else {
			session.viewRun(job.id)
			selectionManager.selectId(FLOW_OVERVIEW_ID)
		}
	}

	function progress(job: Job, waitingNested: boolean, compact = false): string {
		if (job.type === 'QueuedJob') {
			if (!job.running) return 'Queued'
			return isSuspended(job) || waitingNested ? 'Waiting for approval' : 'Running'
		}
		if (!('duration_ms' in job)) return ''
		const duration = formatAutoDuration(job.duration_ms)
		const state = job.canceled ? 'Canceled' : job.success === false ? 'Failed' : undefined
		if (!state) return duration
		return compact ? state : `${state} · ${duration}`
	}

	function continued(runId: string | undefined): string {
		const run = rows.find(({ job }) => job.id === runId)?.job
		return run ? `run ${runLabel(run)}` : 'an earlier run'
	}

	async function refresh() {
		refreshing = true
		await runs.refetch()
		refreshing = false
	}

	async function loadMore() {
		loadingMore = true
		limit += PAGE
		await runs.refetch()
		loadingMore = false
	}
</script>

{#snippet runRow({
	job,
	inputs,
	args,
	outcome,
	different,
	steps,
	startedAtStep,
	continuesRun,
	step
}: Row)}
	{@const target = historyScope?.test(job.id)}
	{@const iteration = target?.iteration}
	{@const through = session?.testedThrough(job.id)}
	{@const current = step !== undefined ? flowSteps.get(step) : undefined}
	{@const missing =
		step !== undefined &&
		(!current ||
			(iteration &&
				current.value.type !== 'forloopflow' &&
				current.value.type !== 'whileloopflow'))}
	{@const end =
		!through &&
		!step &&
		shorterPreviewEnd(job.job_kind, steps ?? topLevelSteps(job.raw_flow), flowStore.val.value)}
	{@const waitingNested = session?.job?.id === job.id && session.waitingNested}
	{@const status = progress(job, waitingNested)}
	{@const selected = job.id === (onPickInputs ? picked : (selectedTest ?? session?.visibleRunId))}
	<ListRow
		class="{width < 240 ? 'px-1.5' : 'px-2'} py-1.5 {selected ? '!bg-surface-accent-selected' : ''}"
		onClick={missing || (onPickInputs && !args) ? undefined : () => choose(job, step, args)}
	>
		{#snippet title()}
			<div
				class="flex w-full min-w-0 flex-wrap items-center gap-y-0.5 {width < 240
					? 'gap-x-1'
					: 'gap-x-1.5'}"
			>
				<TestRunBadge {job} />
				{#if selected}<span class="sr-only" {@attach revealSelected}>Selected</span>{/if}
				<JobStatusIcon {job} stepWaiting={waitingNested ? 'suspended' : undefined} />
				{#if job.type === 'CompletedJob' && (width < 240 || (job.success && !job.canceled))}
					<span class="sr-only"
						>{job.canceled ? 'Canceled' : job.success ? 'Succeeded' : 'Failed'}</span
					>
				{/if}
				<span class="text-xs font-medium text-emphasis" title={step ? `Step ${step}` : undefined}>
					{step !== undefined ? 'Step' : 'Flow'}
				</span>
				<span
					class="font-normal text-primary tabular-nums {width < 240
						? 'ml-auto text-2xs'
						: 'text-xs'}"
					title="{runTitle(job)} · {status}"
				>
					{runLabel(job)}
				</span>
				{#if iteration}
					<Badge small color="indigo">
						{iteration.index === undefined ? 'Iteration test' : `Iteration ${iteration.index + 1}`}
					</Badge>
				{:else if through}
					<Badge small color="indigo" title="Test up to and including step {stepName(through)}">
						Up to {through}
					</Badge>
				{:else if end}
					<Badge
						small
						color="indigo"
						title="Step {end} was the last step included in this test. Your draft has more steps."
					>
						Ends at {end}
					</Badge>
				{:else if startedAtStep}
					<Badge
						small
						color="indigo"
						title="Started at step {startedAtStep}. The steps before it kept the results of {continued(
							continuesRun
						)}."
					>
						From {startedAtStep}
					</Badge>
				{:else if !step && different}
					<span
						class="truncate text-2xs font-normal text-primary"
						title="This run used different steps or settings from {detailPage
							? 'the current version'
							: 'the draft'}.">Flow has changed</span
					>
				{/if}
				{#if width >= 240 || job.type === 'QueuedJob'}
					<span class="ml-auto text-2xs font-normal text-primary" title={status}>
						{width < 320 ? progress(job, waitingNested, true) : status}
					</span>
				{/if}
			</div>
		{/snippet}
		{#snippet subtitle()}
			{#if step !== undefined}
				{@const summary = session?.stepTests.get(job.id)?.inputs}
				<span class="text-primary">
					{#if missing || !current}
						Step {step} · No longer in the flow
					{:else}
						{current.summary || target?.subflow || `Step ${step}`}
					{/if}
				</span>
				{#if target?.subflow}<span title={target.subflow}> · Subflow run</span>{/if}
				{#if summary}<span title={summary}> · {summary}</span>{/if}
				{#if current && session?.stepChangedSinceTest(current, job.id)}
					<span> · Step changed</span>
				{/if}
			{:else}
				<span
					class={historyPane || width < 320
						? 'text-primary line-clamp-2 whitespace-normal break-words'
						: 'text-primary'}
					title={inputs && outcome ? `${inputs} → ${outcome}` : inputs || outcome}
				>
					{#if inputs && outcome}
						{inputs}&nbsp;→ {outcome}
					{:else}
						{inputs || outcome || 'No inputs'}
					{/if}
				</span>
			{/if}
		{/snippet}
	</ListRow>
{/snippet}

{#snippet history()}
	{#if session}
		<div bind:clientWidth={width} class="flex h-full flex-col bg-surface" data-flow-runs-column>
			{#if onTogglePanel}
				<div class="flex h-8 shrink-0 items-center gap-1 border-b px-2">
					<span class="mr-auto truncate text-xs font-semibold text-emphasis">Run history</span>
					{#if rows.length > 1 || filter !== 'all' || runs.current?.more}
						<!-- Shows the active filter by name, so a filtered list never passes for all runs. -->
						<DropdownV2
							items={filterItems}
							placement="bottom-end"
							fixedHeight={false}
							triggerLabel={filter === 'all' ? 'Filter runs' : `Filter runs: ${filterLabel}`}
							class="h-6 min-w-6 shrink-0 justify-center gap-1 rounded-md px-1 text-xs hover:bg-surface-hover {filter ===
							'all'
								? 'text-primary'
								: 'bg-surface-secondary text-emphasis'}"
						>
							{#snippet buttonReplacement()}
								<ListFilter size={14} />
								{#if filter !== 'all'}
									<span class="whitespace-nowrap pr-0.5">{filterLabel}</span>
								{/if}
							{/snippet}
						</DropdownV2>
					{/if}
					<Button
						variant="subtle"
						unifiedSize="xs"
						iconOnly
						startIcon={{ icon: RefreshCw }}
						title="Refresh run history"
						btnClasses="min-h-6 min-w-6"
						loading={refreshing}
						onClick={refresh}
					/>
					{#if detailPage && $pathStore}
						<!-- The runs page holds every run of the flow, with its filters and chart. -->
						<Button
							variant="subtle"
							unifiedSize="xs"
							iconOnly
							startIcon={{ icon: ArrowUpRight }}
							title="All runs of this flow"
							btnClasses="min-h-6 min-w-6"
							href="/runs/{$pathStore}?workspace={opWorkspace?.() ?? ''}"
						/>
					{/if}
					<Button
						variant="subtle"
						unifiedSize="xs"
						iconOnly={!!historyPane}
						btnClasses="min-h-6 min-w-6"
						startIcon={{ icon: historyPane ? PanelRightClose : PanelRightOpen }}
						title={historyPane ? 'Close history panel' : 'Keep run history open'}
						onClick={() => {
							closeOverlay()
							onTogglePanel?.()
						}}
					>
						{historyPane ? '' : 'Keep open'}
					</Button>
				</div>
			{/if}
			{#if rows.length > 6 || runs.current?.more || search}
				<div class="shrink-0 p-1">
					<TextInput
						size="sm"
						bind:value={search}
						inputProps={{
							type: 'search',
							'aria-label': 'Filter loaded runs',
							placeholder:
								width < 240 || runs.current?.more
									? 'Filter loaded runs…'
									: 'Filter by input, step or status…'
						}}
					/>
				</div>
			{/if}
			<div class="min-h-0 overflow-auto">
				<div class="flex flex-col gap-0.5 p-1">
					{#if runs.error}
						<div class="flex flex-wrap items-center gap-2 px-2 py-2 text-xs text-primary">
							The runs could not be loaded.
							<Button variant="subtle" unifiedSize="xs" onClick={refresh} loading={refreshing}>
								Retry
							</Button>
						</div>
					{/if}
					{#if starting && (filter === 'all' || filter === 'flow-test')}
						<ListRow class="rounded-md bg-surface-accent-selected px-2 py-1.5">
							{#snippet title()}
								<div class="flex min-w-0 items-center gap-2">
									<Badge color="subtle" baseClass="!px-1.5">
										<Loader2 size={14} class="motion-safe:animate-spin text-primary" />
									</Badge>
									<span class="text-xs font-medium text-emphasis">Starting</span>
								</div>
							{/snippet}
						</ListRow>
					{/if}
					{#each shownRows as row (row.job.id)}
						{@render runRow(row)}
					{/each}
					{#if runs.current && rows.length > 0 && shownRows.length === 0}
						<p class="px-3 py-4 text-xs text-primary">
							{query
								? 'No matching runs in this list.'
								: filter === 'flow-test'
									? 'No flow tests in these runs.'
									: filter === 'step-test'
										? 'No step tests in these runs.'
										: 'No deployed runs in this list.'}
						</p>
					{/if}
					{#if runs.current === undefined}
						{#if !runs.error}
							<Skeleton layout={[[2.5], 0.5, [2.5], 0.5, [2.5]]} />
						{/if}
					{:else if runs.current.more}
						<Button variant="subtle" unifiedSize="sm" loading={loadingMore} onClick={loadMore}>
							Load {PAGE} more
						</Button>
					{:else if rows.length === 0 && !starting && !runs.error}
						<p class="px-3 py-2 text-xs text-primary">
							{onPickInputs
								? 'No previous inputs'
								: searchPath
									? 'No tests from this browser.'
									: detailPage
										? 'No runs yet.'
										: 'No runs yet. Flow runs and step tests will appear here.'}
						</p>
					{/if}
					{#if !query && searchPath && listed && runs.current && !runs.error && !starting && filter !== 'deployed'}
						{#key searchPath}
							<div class="px-3 pb-2 pt-1">
								<CollapseLink
									text="Other tests at this path"
									class="mb-0 min-h-6 text-primary hover:text-emphasis"
								>
									<p class="break-words py-1 text-xs text-primary">
										Tests at <span class="font-medium text-primary">{searchPath}</span> may come from
										other drafts.
									</p>
									{#await listed.otherTests(searchPath, searchLimit)}
										<Skeleton layout={[[2], 0.5, [2]]} />
									{:then matches}
										{#each matches.jobs.filter( (job) => matchesFilter(job, job.job_kind === 'preview') ) as job (job.id)}
											{@const name =
												job.job_kind === 'preview'
													? `Step ${job.script_path?.split('/').at(-1) ?? ''}`.trim()
													: 'Flow'}
											{@const status =
												job.type === 'CompletedJob' && job.success
													? 'Succeeded'
													: progress(job, false)}
											<Button
												variant="subtle"
												unifiedSize="sm"
												wrapperClasses="w-full"
												btnClasses="w-full justify-start"
												href={`/run/${job.id}?workspace=${encodeURIComponent(job.workspace_id ?? listed.scope.workspace ?? '')}`}
												target="_blank"
												title="{runTitle(job)} · {status}"
												aria-label="{name} · {runTitle(job)} · {status} (opens in a new tab)"
												endIcon={{ icon: ArrowUpRight }}
											>
												<JobStatusIcon {job} />
												<span class="min-w-0 truncate tabular-nums">{runLabel(job)}</span>
												<span class="mr-auto truncate text-primary">
													{width >= 320 && job.created_by ? `${name} · ${job.created_by}` : name}
												</span>
											</Button>
										{:else}
											<p class="py-2 text-xs text-primary">No other tests found.</p>
										{/each}
										{#if matches.more}
											<Button
												variant="subtle"
												unifiedSize="xs"
												btnClasses="min-h-6"
												onClick={() => (searchLimit += PAGE)}>Load more tests</Button
											>
										{/if}
									{:catch}
										<p class="py-2 text-xs text-primary">Could not load other tests.</p>
									{/await}
								</CollapseLink>
							</div>
						{/key}
					{/if}
				</div>
			</div>
		</div>
	{/if}
{/snippet}

{#if onPickInputs}
	{@render history()}
{:else if historyPane}
	<Portal target={historyPane} class="contents">
		{@render history()}
	</Portal>
{:else}
	{#if triggerHost}
		{#key triggerHost}
			<Portal target={triggerHost} class="contents">{@render historyButton()}</Portal>
		{/key}
	{:else}
		{@render historyButton()}
	{/if}
	{#if overlayHost}
		<Portal target={overlayHost} class="contents">{@render overlay()}</Portal>
	{/if}
{/if}

{#snippet historyButton()}
	<Button
		variant="subtle"
		unifiedSize="sm"
		iconOnly={compact}
		startIcon={{ icon: History }}
		selected={overlayOpen}
		title="Run history"
		aria-expanded={overlayOpen}
		bind:element={historyTrigger}
		onClick={() => (overlayOpen ? closeOverlay() : openOverlay())}
	>
		Run history
	</Button>
{/snippet}

<!-- Slides in from the right edge as the hidden sidebar slides in from the left, at the height and
     place the list takes when kept open. Mounted while closed so that it slides out too.
     `data-popover` with its state keeps the graph's shortcuts away from keys pressed in it. -->
{#snippet overlay()}
	<div
		bind:this={overlayCard}
		role="dialog"
		aria-label="Run history"
		tabindex="-1"
		inert={!overlayOpen}
		data-popover
		data-state={overlayOpen ? 'open' : 'closed'}
		onkeydown={(e) => {
			if (e.key !== 'Escape' || e.defaultPrevented) return
			e.preventDefault()
			closeOverlay({ refocus: true })
		}}
		use:pointerDownOutside={{
			capture: true,
			exclude: async () =>
				overlayOpen
					? [
							...(historyTrigger ? [historyTrigger] : []),
							...document.querySelectorAll<HTMLElement>('[data-menu]')
						]
					: [],
			onClickOutside: () => closeOverlay()
		}}
		class="pointer-events-auto absolute bottom-2 right-1 top-1 w-[min(23rem,calc(100%-0.5rem))] overflow-hidden rounded-lg border bg-surface shadow-lg outline-none transition-transform duration-300 ease-in-out motion-reduce:transition-none {overlayOpen
			? 'translate-x-0'
			: 'translate-x-[calc(100%+0.5rem)]'}"
	>
		{@render history()}
	</div>
{/snippet}
