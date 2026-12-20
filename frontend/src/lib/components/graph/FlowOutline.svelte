<script lang="ts">
	import { on } from 'svelte/events'
	import { getContext, onMount, tick, untrack } from 'svelte'
	import FlowModuleIcon from '$lib/components/flows/FlowModuleIcon.svelte'
	import {
		Check,
		ChevronDown,
		ChevronUp,
		ChevronRight,
		CircleAlert,
		CircleDot,
		CircleDashed,
		Pin,
		CodeXml,
		Workflow,
		Repeat,
		GitBranch,
		Columns2,
		Maximize2
	} from 'lucide-svelte'
	import { Button, ListRow } from '$lib/components/common'
	import type { FlowModule, Job } from '$lib/gen'
	import type { GraphModuleState } from './model'
	import type { OnSelectedIteration } from './graphBuilder.svelte'
	import { prettyLanguage } from '$lib/common'
	import { defaultScriptLanguages } from '$lib/scripts'
	import { formatAutoDuration } from '$lib/components/runs/durationAxis'
	import type { FlowEditorContext } from '../flows/types'
	import type { TriggerContext } from '../triggers'
	import { expressionView } from '../flows/expressionView.svelte'
	import { usedPinnedResult } from '../flows/flowMock'
	import { branchExplanation, branchRule, otherwiseItemReason } from '../flows/flowRunBranches'
	import type { FlowTestSession } from '../flows/testing/flowTestSession.svelte'
	import SectionZoomGrip from './SectionZoomGrip.svelte'
	import FlowResultPreview from './FlowResultPreview.svelte'
	import {
		currentFlowPreview,
		recordedStepPreview,
		runInputNames,
		schemaInputNames
	} from './flowEndpointLabel'
	import FlowStartNode from './renderers/nodes/FlowStartNode.svelte'
	import type { GraphEventHandlers } from './graphBuilder.svelte'
	import { getGraphContext } from './graphContext'
	import { getFlowRunStatusContext } from './flowRunStatus.svelte'

	import { MediaQuery, SvelteSet } from 'svelte/reactivity'
	import type { OutlineStructure } from './flowOutline'
	import FlowJobsMenu from '../flows/map/FlowJobsMenu.svelte'
	import { iterationCount, iteratorLength, runFailure } from '../flows/testing/iterationRun'
	import { FLOW_OVERVIEW_ID } from './selectionUtils.svelte'

	let {
		modules,
		session,
		triggerNode,
		showJobStatus,
		structure,
		width,
		runJob,
		states,
		onSelect,
		onSelectedIteration,
		eventHandlers,
		newFlow = false,
		disableAi = false
	}: {
		modules: FlowModule[]
		structure: OutlineStructure
		width: number
		session?: FlowTestSession
		runJob?: Job
		states?: Record<string, GraphModuleState>
		onSelect?: (id: string) => void
		onSelectedIteration?: OnSelectedIteration
		triggerNode: boolean
		showJobStatus: boolean
		eventHandlers: GraphEventHandlers
		newFlow?: boolean
		disableAi?: boolean
	} = $props()

	const graph = getGraphContext()
	const { selectionManager } = graph
	const editor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const triggers = getContext<TriggerContext | undefined>('TriggerContext')
	const run = getFlowRunStatusContext()
	const job = $derived(runJob ?? (showJobStatus ? run?.flowJob : undefined))
	const schema = $derived(editor?.flowStore.val.schema)
	const inputs = $derived(session ? schemaInputNames(schema) : runInputNames(job))
	const result = $derived(graph.showResultValues ? currentFlowPreview(job, session) : undefined)

	const selected = $derived(selectionManager.getSelectedId())
	const extraPaths = new SvelteSet<string>()
	const expanded = new SvelteSet<string>()
	const noHover = new MediaQuery('(hover: none)')
	// Open the path when someone chooses a past failure. A live run must not disturb their layout.
	const historyPath = $derived.by(() => {
		if (!session || session.justTested || !job || session.visibleRunId !== job.id) return
		const failed = runFailure(job)?.id
		if (!failed) return
		const parents = untrack(() => structure.steps.get(failed)?.parents)
		return new SvelteSet(parents?.map(({ id }) => id))
	})
	let scroller: HTMLDivElement
	const broad = $derived(structure.deep && width >= 600)
	function reveal(target: string) {
		const id = structure.steps.has(target) ? target : target.replace(/-branch-(?:default|\d+)$/, '')
		const step = structure.steps.get(id)
		if (zoomed && id !== zoomed && !step?.parents.some((p) => p.id === zoomed)) views = []
		if (!structure.deep || !step) return
		for (const parent of step.parents) {
			if (!historyPath?.has(parent.id)) expanded.add(parent.id)
			if (structure.steps.get(parent.id)?.step.value.type !== 'branchone') continue
			const taken = run?.getModuleState(parent.id)?.branchChosen
			if (taken != null && taken !== parent.branch) {
				extraPaths.add(`${parent.id}-branch-${parent.branch ? parent.branch - 1 : 'default'}`)
			}
		}

		// A link in the inspector can point outside the current viewport. Leave an
		// already visible step exactly where the reader found it.
		void tick().then(() => {
			const row = scroller?.querySelector<HTMLElement>(`[data-outline-step="${CSS.escape(id)}"]`)
			if (!row?.isConnected) return
			const box = row.getBoundingClientRect()
			const area = scroller.getBoundingClientRect()
			if (box.top < area.top || box.bottom > area.bottom) {
				scroller.scrollTop += box.top - area.top - (area.height - box.height) / 2
			}
		})
	}

	onMount(() => {
		const failed = selected === FLOW_OVERVIEW_ID && runJob ? runFailure(runJob)?.id : undefined
		reveal(failed ?? selected)
		return selectionManager.onSelectIntent((id) => untrack(() => reveal(id)))
	})

	let views = $state.raw<{ id: string; top: number }[]>([])
	const zoomed = $derived(views.at(-1)?.id)

	function sectionById(id: string) {
		return scroller?.querySelector<HTMLElement>(`[data-outline-section="${CSS.escape(id)}"]`)
	}

	function centerSection(section: HTMLElement) {
		const id = section.dataset.outlineSection!
		const paper = section.closest<HTMLElement>('[data-outline-drawing]')!
		let sizeKey: string
		function fit() {
			if (
				!paper.offsetWidth ||
				!section.offsetWidth ||
				!section.offsetHeight ||
				!scroller?.isConnected
			)
				return
			// ResizeObserver reports the initial size too. Recentring then would undo a restored scroll position.
			const key = [
				scroller.clientWidth,
				scroller.clientHeight,
				section.offsetWidth,
				section.offsetHeight
			].join()
			if (key === sizeKey) return
			sizeKey = key
			const base = paper.getBoundingClientRect()
			const box = section.getBoundingClientRect()
			const oldScale = base.width / paper.offsetWidth
			const margin = scroller.clientWidth > 540 ? 64 : 24
			const scale = Math.max(
				1,
				Math.min(
					1.35,
					(scroller.clientWidth - 52) / section.offsetWidth,
					(scroller.clientHeight - margin * 2) / section.offsetHeight
				)
			)
			const center = (box.x + box.width / 2 - base.x) / oldScale
			const left = (scroller.clientWidth - paper.offsetWidth) / 2
			const dx = scroller.clientWidth / 2 - left - center * scale
			const top = Math.max(margin, (scroller.clientHeight - section.offsetHeight * scale) / 2)
			// Include the canvas padding when centering, since the toolbar floats over the graph.
			const dy = top - paper.offsetTop - ((box.y - base.y) / oldScale) * scale
			paper.style.transform = `translate(${dx}px, ${Math.max(0, dy)}px) scale(${scale})`
			scroller.scrollTop = Math.max(0, -dy)
		}
		fit()
		const size = new ResizeObserver(fit)
		size.observe(scroller)
		size.observe(section)
		return () => {
			size.disconnect()
			paper.style.removeProperty('transform')
			// A different loop item can take a path that omits the focused section.
			if (zoomed === id) {
				void tick().then(() => {
					if (!scroller?.isConnected || zoomed !== id || sectionById(id)) return
					const parent = views.findLastIndex((view) => sectionById(view.id))
					views = views.slice(0, parent + 1)
				})
			}
		}
	}

	async function zoom(id: string) {
		if (zoomed !== id) {
			views = [...views, { id, top: scroller.scrollTop }]
			if (noHover.current) {
				await tick()
				sectionById(id)
					?.querySelector<HTMLElement>(':scope > [data-zoom-frame] button')
					?.focus({ preventScroll: true })
			}
			return
		}
		const last = views.at(-1)
		if (!last) return
		views = views.slice(0, -1)
		await tick()
		if (scroller?.isConnected) {
			scroller.scrollTop = last.top
			sectionById(last.id)
				?.querySelector<HTMLElement>(
					':scope > [data-zoom-frame] button, :scope > [data-outline-step] [data-zoom-to]'
				)
				?.focus({ preventScroll: true })
		}
	}

	onMount(() =>
		on(scroller, 'keydown', (event) => {
			const last = views.at(-1)
			if (event.key !== 'Escape' || event.defaultPrevented || !last) return
			event.preventDefault()
			event.stopPropagation()
			void zoom(last.id)
		})
	)

	function select(id: string, result = false) {
		if (!session) {
			selectionManager.selectId(id)
			onSelect?.(id)
		} else if (result) {
			session.openRunStep(id, selectionManager)
		} else {
			if (id === 'Trigger' && triggers) triggers.triggersState.selectedTriggerIndex = undefined
			selectionManager.selectId(id, { openPanel: true })
		}
	}

	function stepTitle({ id, summary, value }: FlowModule) {
		if (summary) return summary
		if ('path' in value && value.path) return value.path
		switch (value.type) {
			case 'branchone':
				return 'Choose a path'
			case 'branchall':
				return value.parallel === false ? 'Run in order' : 'Run in parallel'
			case 'forloopflow':
				return 'For each item'
			case 'whileloopflow':
				return 'While loop'
			case 'rawscript':
				return defaultScriptLanguages[value.language] ?? prettyLanguage(value.language)
			default:
				return `Step ${id}`
		}
	}
</script>

{#snippet iteration(step: FlowModule)}
	{@const state = showJobStatus ? run?.getModuleState(step.id) : undefined}
	{#if job && state?.flow_jobs?.length && !run?.stale?.has(step.id)}
		{@const current = state.selectedForloopIndex ?? 0}
		{@const index = current === -1 ? state.flow_jobs.length - 1 : current}
		{@const total = iteratorLength(step, job, session?.moduleStates ?? states ?? {})}
		<div class="relative flex min-w-0 flex-wrap items-center gap-x-2 gap-y-1 text-xs">
			<FlowJobsMenu
				moduleId={step.id}
				id={`overview-${step.id}`}
				flowJobs={state.flow_jobs}
				flowJobsSuccess={state.flow_jobs_success}
				flowJobsLabels={state.flow_jobs_labels}
				selected={index}
				positionText={total != null ? `of ${total}` : iterationCount(step, state)}
				selectedManually={state.selectedForLoopSetManually}
				onSelectedIteration={session?.selectIteration ?? onSelectedIteration}
			/>
		</div>
	{/if}
{/snippet}

{#snippet stem(compact = false)}
	<div
		aria-hidden="true"
		class={structure.deep
			? 'mx-auto w-px bg-current text-secondary opacity-40 ' + (compact ? 'h-2' : 'h-4')
			: 'ml-5 h-5 border-l'}
	></div>
{/snippet}

{#snippet path(
	id: string,
	index: number,
	label: string,
	steps: FlowModule[],
	chosen: boolean,
	depth: number,
	lane: boolean,
	detail?: string,
	code = false,
	missed = false,
	inline = false
)}
	{@const branchId = `${id}-branch-${index < 0 ? 'default' : index}`}
	{@const canFold = structure.deep && missed && steps.length > 0}
	{@const closed = canFold && !extraPaths.has(branchId)}
	<div class={inline ? 'contents' : lane ? 'flex min-w-0 flex-col px-2' : 'min-w-0'}>
		<div class={inline ? 'row-start-1 mx-auto min-w-0 w-full max-w-60' : 'contents'}>
			<Button
				unifiedSize="sm"
				variant="subtle"
				btnClasses="h-auto min-h-7 px-2 py-2 text-left"
				aria-expanded={canFold ? !closed : undefined}
				onClick={() => {
					if (!canFold) {
						if (!session && structure.steps.get(id)?.step.value.type === 'branchall') {
							const jobId = states?.[id]?.flow_jobs?.[index]
							if (jobId)
								onSelectedIteration?.({ id: jobId, index, moduleId: id, manuallySet: true })
						}
						select(session ? branchId : id)
					} else if (closed) extraPaths.add(branchId)
					else extraPaths.delete(branchId)
				}}
			>
				<span class="flex w-full items-start gap-2 min-w-0 {lane ? 'justify-center' : ''}">
					{#if chosen}
						<Check size={16} class="shrink-0 text-green-600 dark:text-green-400" />
						<span class="sr-only">Taken in this run</span>
					{:else if canFold}
						{#if closed}<ChevronRight size={16} class="shrink-0 text-secondary" />
						{:else}<ChevronDown size={16} class="shrink-0 text-secondary" />{/if}
					{:else if !lane}
						<GitBranch size={16} class="shrink-0 text-secondary" />
					{/if}
					<span
						class="min-w-0 whitespace-normal break-words text-xs {chosen
							? 'text-emphasis'
							: 'text-primary'}"
					>
						<span class:font-mono={code}>{label}</span>
						{#if detail && !closed}
							<span class="block font-normal text-primary">{detail}</span>
						{/if}
					</span>
					{#if missed}
						<span class="min-w-0 max-w-24 whitespace-normal text-right font-normal text-primary"
							>Not taken</span
						>
					{/if}
				</span>
			</Button>
		</div>
		{#if !closed && steps.length}
			<div class={inline ? 'col-span-2 row-start-2' : lane ? '' : 'ml-4 border-l pl-3'}>
				{@render rows(steps, depth + 1, !inline)}
			</div>
		{/if}
		{#if lane && !inline}<div
				aria-hidden="true"
				class="mx-auto w-px grow bg-current text-secondary opacity-40"
			></div>{/if}
	</div>
{/snippet}

{#snippet rows(items: FlowModule[], depth = 0, inset = false)}
	{#each items.filter((item) => structure.steps.has(item.id)) as item, i (item.id)}
		{@const { id, value } = item}
		{@const state = showJobStatus || session ? run?.getModuleState(id) : undefined}
		{@const edited = !!session && session.editedSinceResult(item)}
		{@const kept = showJobStatus && run?.keptSteps?.has(id)}
		{@const missed = showJobStatus && run?.didNotRun(id)}
		{@const completed = state?.type === 'Success' || state?.type === 'Failure'}
		{@const preview =
			!graph.showResultValues || kept || missed
				? undefined
				: recordedStepPreview(item, state, inset)}
		{@const pinned = !kept && !missed && usedPinnedResult(item.mock, state)}
		{@const duration = state?.duration_ms}
		{@const decision = value.type === 'branchone' || value.type === 'branchall'}
		{@const loop = value.type === 'forloopflow' || value.type === 'whileloopflow'}
		{@const children = structure.steps.get(id)?.children ?? 0}
		{@const section = structure.deep && children > 0}
		{@const foldable = section && depth !== 1}
		{@const framed = section && id === zoomed}
		{@const canZoom =
			section &&
			(!zoomed || framed || structure.steps.get(id)?.parents.some((p) => p.id === zoomed))}
		{@const folded =
			foldable && !expanded.has(id) && !historyPath?.has(id) && !views.some((v) => v.id === id)}
		{@const canFold = foldable && !framed && canZoom}
		{@const inlineZoom = canZoom && !framed && noHover.current}
		{@const hasActions = canFold || inlineZoom}
		{@const failed = state?.type === 'Failure' && !missed && !kept}
		{#if !depth || (structure.deep && i > 0)}
			{@render stem(depth > 0)}
		{/if}
		<div
			data-outline-section={section ? id : undefined}
			{@attach framed ? centerSection : undefined}
			class={section ? `relative mx-auto w-full ${folded ? 'max-w-xs' : ''}` : 'contents'}
		>
			{#if canZoom && !inlineZoom}
				<SectionZoomGrip
					label={stepTitle(item)}
					active={framed}
					restore={framed}
					onZoom={() => zoom(id)}
				/>
			{/if}
			{#snippet groupActions()}
				{#if canFold}
					<Button
						unifiedSize="sm"
						variant="subtle"
						aria-expanded={!folded}
						aria-label={`${folded ? 'Show' : 'Hide'} ${children} ${children === 1 ? 'step' : 'steps'} in ${stepTitle(item)}`}
						title={folded ? 'Expand steps' : 'Collapse steps'}
						endIcon={{ icon: folded ? ChevronDown : ChevronUp }}
						iconOnly={!folded}
						onClick={() => {
							if (folded) expanded.add(id)
							else {
								expanded.delete(id)
								historyPath?.delete(id)
							}
						}}
					>
						{#if folded}{children} {children === 1 ? 'step' : 'steps'}{/if}
					</Button>
				{/if}
				{#if inlineZoom}
					<Button
						data-zoom-to
						unifiedSize="sm"
						variant="subtle"
						iconOnly
						title={`Zoom to ${stepTitle(item)}`}
						aria-label={`Zoom to ${stepTitle(item)}`}
						startIcon={{ icon: Maximize2 }}
						onClick={() => zoom(id)}
					/>
				{/if}
			{/snippet}
			<div
				data-outline-step={id}
				data-outline-selected={selected === id || undefined}
				class={structure.deep
					? `mx-auto w-full max-w-xs rounded-md border p-1 ${missed ? 'border-dashed' : 'bg-surface-tertiary'} ${selected === id ? '!border-accent' : ''}`
					: !depth
						? 'rounded-md border bg-surface-tertiary p-1'
						: 'min-w-0'}
			>
				<ListRow
					class={`w-full gap-1 px-2 ${hasActions ? 'py-1 pr-0' : 'py-2'} ${selected === id ? 'bg-surface-accent-selected' : ''}`}
					trailing={hasActions ? groupActions : undefined}
					onClick={() => select(id, !decision && !loop && completed && !missed)}
				>
					{#snippet title()}
						<span class="flex w-full min-w-0 items-center gap-2 text-xs" class:min-h-6={hasActions}>
							{#if missed}
								<CircleDashed size={16} class="shrink-0 text-secondary" />
							{:else if failed && (folded || !children)}
								<CircleAlert size={16} class="shrink-0 text-red-600 dark:text-red-400" />
								<span class="sr-only">Failed</span>
							{:else if pinned}
								<Pin size={16} class="shrink-0 text-secondary" />
							{:else if state?.type === 'Success' && !missed && !kept}
								<Check size={16} class="shrink-0 text-green-600 dark:text-green-400" />
								<span class="sr-only">Succeeded</span>
							{:else if state?.type === 'InProgress'}
								<CircleDot size={16} class="shrink-0 text-orange-600 dark:text-orange-400" />
							{:else if loop}
								<Repeat size={16} class="shrink-0 text-secondary" />
							{:else if decision}
								{#if value.type === 'branchall'}<Columns2
										size={16}
										class="shrink-0 text-secondary"
									/>{:else}<GitBranch size={16} class="shrink-0 text-secondary" />{/if}
							{:else if value.type === 'rawscript' || value.type === 'script' || value.type === 'flow'}
								<span class="shrink-0"><FlowModuleIcon module={item} size={16} /></span>
							{:else}
								<CodeXml size={16} class="shrink-0 text-secondary" />
							{/if}
							<span
								class="min-w-0 grow whitespace-normal break-words {missed
									? 'text-primary font-normal'
									: 'text-emphasis'}"
							>
								{#if graph.showStepIds}<span class="font-mono text-secondary">{id}</span>
								{/if}{stepTitle(item)}
								{#if preview}<span
										class={['flex', edited && 'opacity-50']}
										title={edited ? 'Edited since this result' : undefined}
										><FlowResultPreview {preview} /></span
									>{/if}
							</span>
							<span class="shrink-0 font-normal text-primary">
								{#if missed}Not run
								{:else if kept}Kept
								{:else if pinned}Pinned
								{:else if state?.approval_wait}Waiting for approval
								{:else if state?.type === 'InProgress'}Running
								{:else if value.type === 'branchall' && !folded}{value.parallel === false
										? 'In order'
										: 'In parallel'}
								{:else if !children && completed && duration != null}{formatAutoDuration(duration)}
								{/if}
							</span>
						</span>
					{/snippet}
				</ListRow>
				{#if loop && state?.flow_jobs?.length}
					<div class="ml-8 mb-2">{@render iteration(item)}</div>
				{/if}
			</div>
			{#if !folded}
				{#if value.type === 'branchone' || value.type === 'branchall'}
					{@const split =
						broad &&
						!inset &&
						(value.type === 'branchall'
							? value.parallel !== false && value.branches.length === 2
							: value.branches.length +
									(value.default.length || state?.branchChosen === 0 ? 1 : 0) ===
								2)}
					{@const chosen =
						value.type === 'branchone' && !edited && !kept && !missed
							? state?.branchChosen
							: undefined}
					{@const inline =
						split &&
						chosen != null &&
						value.type === 'branchone' &&
						!value.branches.some(
							(_, i) => chosen !== i + 1 && extraPaths.has(`${id}-branch-${i}`)
						) &&
						!(chosen !== 0 && extraPaths.has(`${id}-branch-default`))}
					{#if split && !inline}
						{@render stem(true)}
						<div
							aria-hidden="true"
							class="mx-auto h-3 w-1/2 rounded-t-xl border-x border-t !border-current text-secondary opacity-40"
						></div>
					{/if}
					<div class={split ? 'grid grid-cols-2' : structure.deep ? 'mx-auto max-w-xs' : ''}>
						{#if value.type === 'branchone'}
							{@const why =
								job && chosen != null
									? branchExplanation(job, id, session?.inputSchemas.get(job.id))
									: undefined}
							{@const code = expressionView.val === 'javascript'}
							{#each value.branches as branch, n (n)}
								{@const rule = code ? branch.expr : branchRule(branch.expr, schema)}
								{@const label =
									branch.summary ||
									(session && branch.expr === 'false'
										? 'Set a condition'
										: rule || `Condition ${n + 1}`)}
								{@const hint = !code ? session?.draftBranchHint(id, n + 1) : undefined}
								{@render path(
									id,
									n,
									label,
									branch.modules,
									chosen === n + 1,
									depth,
									split,
									chosen === n + 1 && why
										? why
										: (hint ??
												(branch.summary && (!job || (!edited && !missed && !kept && structure.deep))
													? rule
													: undefined)),
									code && !branch.summary,
									chosen != null && chosen !== n + 1,
									inline
								)}
							{/each}
							{#if value.default.length || chosen === 0 || !structure.deep}
								{@render path(
									id,
									-1,
									'Otherwise',
									value.default,
									chosen === 0,
									depth,
									split,
									chosen === 0
										? (why ??
												otherwiseItemReason(
													value.branches.length === 1 ? value.branches[0].expr : undefined,
													state?.args?.iter?.value
												))
										: !code
											? session?.draftBranchHint(id, 0)
											: undefined,
									false,
									chosen != null && chosen !== 0,
									inline
								)}
							{/if}
						{:else}
							{#each value.branches as branch, n (n)}
								{@render path(
									id,
									n,
									branch.summary || `Branch ${n + 1}`,
									branch.modules,
									false,
									depth,
									split
								)}
							{/each}
						{/if}
					</div>
					{#if split && !inline}
						<div
							aria-hidden="true"
							class="mx-auto h-3 w-1/2 rounded-b-xl border-x border-b !border-current text-secondary opacity-40"
						></div>
					{/if}
				{:else if value.type === 'forloopflow' || value.type === 'whileloopflow'}
					{#if structure.deep}{@render stem(true)}{/if}
					<div class={structure.deep ? '' : 'ml-4 border-l pl-1'}
						>{@render rows(value.modules, depth + 1, inset)}</div
					>
				{/if}
			{/if}
		</div>
	{/each}
{/snippet}

<div
	data-flow-scroll
	role="group"
	aria-label="Flow overview"
	bind:this={scroller}
	class="absolute inset-x-0 top-0 bottom-14 overflow-y-auto overflow-x-hidden bg-surface-secondary px-4 pb-4 {session
		? 'pt-12'
		: 'pt-3'}"
>
	<div
		data-outline-drawing
		data-outline-main
		class={structure.deep ? 'relative mx-auto max-w-2xl origin-top-left' : ''}
	>
		<div class={structure.deep ? 'mx-auto w-[275px] max-w-full' : ''}>
			<FlowStartNode
				{eventHandlers}
				editMode={!!session}
				{newFlow}
				{disableAi}
				showTriggers={triggerNode}
				{inputs}
				inline
			/>
		</div>
		{@render rows(modules)}
		{@render stem()}
		<div
			class={structure.deep
				? 'mx-auto w-fit max-w-full rounded-md border bg-surface-tertiary p-1'
				: ''}
		>
			<ListRow class="w-full py-2" onClick={() => select('Result')}>
				{#snippet title()}
					<Workflow class="shrink-0 self-center text-secondary" size={16} />
					{#if result}
						<FlowResultPreview scope="flow" preview={result} />
					{:else}
						<span class="mr-auto shrink-0 text-xs text-primary">Flow result</span>
					{/if}
					<ChevronRight class="shrink-0 self-center text-secondary" size={16} />
				{/snippet}
			</ListRow></div
		>
	</div>
</div>
