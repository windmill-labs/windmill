<script lang="ts">
	import {
		Ban,
		Circle,
		CircleCheck,
		CircleX,
		Clock,
		Hourglass,
		Loader2,
		TriangleAlert,
		ArrowDownToLine,
		ArrowDownFromLine,
		ExternalLink
	} from 'lucide-svelte'
	import ObjectViewer from './propertyPicker/ObjectViewer.svelte'
	import LogViewer from './LogViewer.svelte'
	import FlowLogViewer from './FlowLogViewer.svelte'
	import type { FlowModule, FlowModuleValue, FlowStatusModule, Job } from '$lib/gen'
	import { twMerge } from 'tailwind-merge'
	import FlowJobsMenu from './flows/map/FlowJobsMenu.svelte'
	import { Badge, Button } from './common'
	import { HOVER_ACTIONS_CLASS } from './common/table/unruledList'
	import type { GraphModuleState } from './graph/model'
	import { flowLogOutput, stepLogOutput } from './flowLogOutput'
	import { WM_LOGS_SKIPPED } from '$lib/consts'
	import FlowLogRow from './FlowLogRow.svelte'
	import FlowTimelineBar from './FlowTimelineBar.svelte'
	import { getActiveReplay } from './recording/replay.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	type RootJobData = Partial<Job>
	type LogStatus = FlowStatusModule['type'] | 'Canceled'

	const statusIcons = {
		Canceled: { icon: Ban, label: 'Canceled', color: 'text-secondary' },
		Failure: { icon: CircleX, label: 'Failed', color: 'text-red-500' },
		Success: { icon: CircleCheck, label: 'Succeeded', color: 'text-green-500' },
		InProgress: { icon: Loader2, label: 'Running', color: 'animate-spin text-blue-500' },
		WaitingForEvents: { icon: Hourglass, label: 'Waiting for events', color: 'text-violet-500' },
		WaitingForExecutor: { icon: Clock, label: 'Waiting for a worker', color: 'text-secondary' },
		WaitingForPriorSteps: { icon: Circle, label: 'Not started', color: 'text-secondary' }
	}

	interface Props {
		modules: FlowModule[]
		keptSteps: ReadonlySet<string>
		localModuleStates: Record<string, GraphModuleState>
		rootJob: RootJobData | undefined
		expandedRows: Record<string, boolean>
		allExpanded?: boolean
		showResultsInputs?: boolean
		toggleExpanded: (id: string) => void
		workspaceId: string | undefined
		render: boolean
		level?: number
		flowId: string
		onSelectedIteration?: (
			detail:
				| { id: string; index: number; manuallySet: true; moduleId: string }
				| { manuallySet: false; moduleId: string }
		) => Promise<void>
		flowSummary?: string
		isIteration?: boolean
		currentId?: string | null
		showSystemLogs: boolean
		resolvedLogs: Map<string, string>
		select: (id: string) => void
		timelineMin?: number
		timelineTotal?: number
		timelineItems?: Record<
			string,
			Array<{ created_at?: number; started_at?: number; duration_ms?: number; id: string }>
		>
		timelineNow: number
		showTimeline?: boolean
	}

	let {
		modules,
		keptSteps,
		localModuleStates,
		rootJob,
		expandedRows,
		allExpanded,
		showResultsInputs,
		toggleExpanded,
		workspaceId,
		render,
		level = 0,
		flowId = 'root',
		onSelectedIteration,
		flowSummary,
		isIteration = false,
		currentId,
		showSystemLogs,
		resolvedLogs,
		select,
		timelineMin: timelineMinAbsolute,
		timelineTotal: timelineTotalAbsolute,
		timelineItems,
		timelineNow,
		showTimeline = false
	}: Props = $props()

	let isReplay = $derived(!!getActiveReplay())
	const scope = $derived(level === 0 ? 'Flow' : isIteration ? 'Iteration' : 'Branch')
	const keptFlow = $derived(
		level > 0 && rootJob?.id && modules.length > 0 && modules.every((m) => keptSteps.has(m.id))
	)

	function getJobLink(jobId: string | undefined): string {
		if (!jobId) return ''
		return `/run/${jobId}?workspace=${workspaceId ?? $operatingWorkspace}`
	}

	function stepKind(type: FlowModuleValue['type']): string {
		switch (type) {
			case 'forloopflow':
				return 'For loop'
			case 'whileloopflow':
				return 'While loop'
			case 'branchall':
				return 'Branch to all'
			case 'branchone':
				return 'Branch to one'
			case 'flow':
				return 'Subflow'
			default:
				return 'Step'
		}
	}

	function getFlowStatus(job: RootJobData | undefined): LogStatus | undefined {
		if (!job) return undefined
		if (job.type === 'CompletedJob') {
			if (job.canceled) return 'Canceled'
			return job.success ? 'Success' : 'Failure'
		} else if (job.type === 'QueuedJob') {
			return 'InProgress'
		} else {
			return undefined
		}
	}

	// Cancellation leaves the interrupted module in Failure. Earlier failures may be genuine.
	function interrupted(id: string) {
		const status = rootJob?.flow_status
		const step = localModuleStates[id]
		return (
			!!rootJob?.canceled &&
			step?.type === 'Failure' &&
			(status?.modules?.[status.step]?.id === id || step.result?.error?.name === 'Canceled')
		)
	}

	function getStepProgress(job: RootJobData | undefined, totalSteps: number): string {
		if (!job || totalSteps === 0) return ''

		// If flow is completed, show total steps
		if (job.type === 'CompletedJob') {
			return `${totalSteps} step${totalSteps === 1 ? '' : 's'}`
		}

		// If flow is running, use flow_status.step if available (like JobStatus.svelte)
		if (job.type === 'QueuedJob') {
			if (job.flow_status?.step !== undefined) {
				const currentStep = (job.flow_status.step ?? 0) + 1
				return `Step ${currentStep} of ${totalSteps}`
			}

			return ''
		}

		return ''
	}

	function isExpanded(id: string): boolean {
		return expandedRows[id] ?? allExpanded ?? true
	}

	function hasEmptySubflow(stepId: string, stepType: FlowModuleValue['type'] | undefined): boolean {
		const state = localModuleStates[stepId]

		if (!state || !stepType) return false
		return (
			['forloopflow', 'whileloopflow'].includes(stepType) &&
			(!state.flow_jobs || state.flow_jobs.length === 0)
		)
	}

	// Find all parents of error steps
	function findParentsOfErrors(modules: FlowModule[]): Set<string> {
		const parentsWithErrors = new Set<string>()

		function traverseModules(modules: FlowModule[], parentId?: string) {
			let hasChildError = false

			for (const module of modules) {
				let currentEntryHasError = false

				// Check if this entry has subflows with errors
				if (
					module.value.type === 'forloopflow' ||
					(module.value.type === 'whileloopflow' && module.value.modules.length > 0)
				) {
					const subflowHasError = traverseModules(module.value.modules, module.id)
					if (subflowHasError) {
						currentEntryHasError = true
						parentsWithErrors.add(module.id)
					}
				} else if (module.value.type === 'branchone' || module.value.type === 'branchall') {
					if (module.value.branches.length > 0) {
						for (const branch of module.value.branches) {
							const subflowHasError = traverseModules(branch.modules, module.id)
							if (subflowHasError) {
								currentEntryHasError = true
								parentsWithErrors.add(module.id)
							}
						}
					}
					if (module.value.type === 'branchone' && module.value.default.length > 0) {
						// Also check default branch
						const subflowHasError = traverseModules(module.value.default, module.id)
						if (subflowHasError) {
							currentEntryHasError = true
							parentsWithErrors.add(module.id)
						}
					}
				}

				// Check if this entry itself has an error (but don't flag it - only its parents)
				const stepStatus = localModuleStates[module.id]?.type
				if (stepStatus === 'Failure' && !interrupted(module.id)) {
					currentEntryHasError = true
					// Don't add the entry itself to parentsWithErrors
				}

				// If this entry has an error, mark its parent
				if (currentEntryHasError && parentId) {
					parentsWithErrors.add(parentId)
					hasChildError = true
				}
			}

			return hasChildError
		}

		traverseModules(modules, flowId)
		return parentsWithErrors
	}

	function displayLogs(id: string | undefined, logs: string | undefined, isFlow = false) {
		if (!logs) return ''
		if (id && logs.startsWith(WM_LOGS_SKIPPED)) logs = resolvedLogs.get(id) ?? logs
		if (showSystemLogs) return logs
		return isFlow ? flowLogOutput(logs) : stepLogOutput(logs)
	}

	const flowInfo = $derived.by(() => {
		if (!rootJob) return undefined
		const parentsWithErrors = showTimeline ? findParentsOfErrors(modules) : undefined
		return {
			jobId: rootJob.id,
			inputs: rootJob.args || {},
			result: rootJob.type === 'CompletedJob' ? rootJob.result : undefined,
			logs: displayLogs(rootJob.id, rootJob.logs, true),
			status: rootJob.type,
			hasErrors: parentsWithErrors?.has(flowId),
			parentsWithErrors
		}
	})

	let useRelativeTimeline = $state(false)

	function isCurrent(itemId: string): boolean {
		return currentId === itemId
	}

	const visibleModules = $derived(
		showTimeline
			? modules
			: modules.filter(({ id }) => {
					const state = localModuleStates[id]
					return (
						state?.logs || state?.job_id || (state?.type && state.type !== 'WaitingForPriorSteps')
					)
				})
	)

	function hasSubflows(module: FlowModule) {
		return (
			module.value.type === 'forloopflow' ||
			module.value.type === 'whileloopflow' ||
			module.value.type === 'branchall' ||
			module.value.type === 'branchone'
		)
	}

	function getSubflows(module: FlowModule) {
		const subflows: Array<{ modules: FlowModule[]; label: string; flowId: string }> = []

		if (module.value.type === 'forloopflow' || module.value.type === 'whileloopflow') {
			const loop = localModuleStates[module.id]
			subflows.push({
				modules: module.value.modules,
				label: loop?.flow_jobs?.length
					? `Iteration ${(loop.selectedForloopIndex ?? 0) + 1}`
					: 'Loop body',
				flowId: `${module.id}-subflow`
			})
		} else if (module.value.type === 'branchall' || module.value.type === 'branchone') {
			// Add default branch for branchone
			if (module.value.type === 'branchone') {
				subflows.push({
					modules: module.value.default,
					label: 'Otherwise',
					flowId: `${module.id}-subflow-default`
				})
			}

			// Add all branches
			for (let i = 0; i < module.value.branches.length; i++) {
				const branch = module.value.branches[i]
				subflows.push({
					modules: branch.modules,
					label: branch.summary || `Branch ${i + 1}`,
					flowId: `${module.id}-subflow-${i}`
				})
			}
		}

		return subflows
	}

	const { timelineMin, timelineTotal } = $derived({
		timelineMin:
			useRelativeTimeline && rootJob?.started_at
				? new Date(rootJob.started_at).getTime()
				: timelineMinAbsolute,
		timelineTotal:
			useRelativeTimeline && rootJob?.['duration_ms']
				? rootJob['duration_ms']
				: timelineTotalAbsolute
	})

	function getSubflowJob(
		moduleId: string,
		idx: number,
		branchChosen: number | undefined,
		moduleType: FlowModuleValue['type']
	) {
		// if a branch is chosen, ignore the other branches
		if (branchChosen !== undefined && branchChosen !== idx) {
			return undefined
		}

		const state = localModuleStates[moduleId]
		if (!state?.type || state.type === 'WaitingForPriorSteps') return undefined
		let jobType =
			state.type === 'Failure' || state.type === 'Success' ? 'CompletedJob' : 'QueuedJob'
		let jobId = state.job_id
		let success = state.type === 'Success'
		let result = state.result
		let logs = state.logs
		let args = state.args

		// if the subflow is part of a loop or branchAll
		if (state.flow_jobs) {
			const loop = moduleType === 'forloopflow' || moduleType === 'whileloopflow'
			const selected = loop ? (state.selectedForloopIndex ?? idx) : idx
			const index = selected === -1 ? state.flow_jobs.length - 1 : selected
			jobId = state.flow_jobs[index]
			if (!jobId) return
			const member = state.branchJobs?.[jobId] ?? (jobId === state.job_id ? state : undefined)
			logs = member?.logs
			args = member?.args
			result = member ? member.result : state.flow_jobs_results?.[index]
			const completed = state.flow_jobs_success?.[index]
			success = completed ?? member?.memberType === 'Success'
			jobType = completed != null || member?.memberType === 'Success' || member?.memberType === 'Failure'
				? 'CompletedJob'
				: 'QueuedJob'
		}
		const timelineItem = timelineItems?.[moduleId]?.find((item) => item.id === jobId)
		return {
			id: jobId,
			type: jobType,
			logs,
			result,
			args,
			success,
			canceled: interrupted(moduleId) && (!state.flow_jobs || result?.error?.name === 'Canceled'),
			started_at: timelineItem?.started_at,
			created_at: timelineItem?.created_at,
			duration_ms: timelineItem?.duration_ms
		} as RootJobData
	}

	function getSelectedIndex(
		moduleId: string,
		moduleItems:
			| Array<{ created_at?: number; started_at?: number; duration_ms?: number; id: string }>
			| undefined
	) {
		if (!moduleItems || !localModuleStates[moduleId]) return undefined

		const idToFind =
			localModuleStates[moduleId].selectedForloop ?? localModuleStates[moduleId].job_id
		const index = moduleItems?.findIndex((item) => item.id === idToFind)
		if (index === -1) {
			return undefined
		}
		return index
	}

	function isJobFailure(jobId?: string, moduleId?: string) {
		if (!moduleId) {
			return getFlowStatus(rootJob) === 'Failure'
		}
		// if a jobId is provided, check the flow_jobs_success array for a specific job
		if (localModuleStates[moduleId]?.flow_jobs_success && !!jobId) {
			const index = localModuleStates[moduleId]?.flow_jobs?.indexOf(jobId)
			if (index !== undefined && index >= 0) {
				return localModuleStates[moduleId]?.flow_jobs_success?.[index] === false
			}
		}
		return localModuleStates[moduleId]?.type === 'Failure' && !interrupted(moduleId)
	}
</script>

{#snippet statusIcon(status: LogStatus | undefined, hasErrors?: boolean)}
	{@const { icon: Icon, label, color } = statusIcons[status ?? 'WaitingForPriorSteps']}
	{#if showTimeline || (status && status !== 'Success' && status !== 'WaitingForPriorSteps')}
		<span class="shrink-0 {color}" title={label}>
			<Icon size={14} /><span class="sr-only">{label}</span>
		</span>
	{/if}
	{#if hasErrors && status !== 'Failure'}
		<span class="shrink-0 text-red-500" title="A step in this flow failed">
			<TriangleAlert size={16} /><span class="sr-only">A step in this flow failed</span>
		</span>
	{/if}
{/snippet}

{#snippet keptBadge()}
	<Badge
		small
		wrapperClass="ml-1"
		title="These logs come from an earlier run. This step did not run again."
	>
		Kept
	</Badge>
{/snippet}

{#snippet jobLink(id?: string)}
	{#if !isReplay}
		<div class="w-5 shrink-0 {HOVER_ACTIONS_CLASS} [@media(hover:none)]:*:opacity-100">
			{#if id}
				<Button
					href={getJobLink(id)}
					target="_blank"
					rel="noopener noreferrer"
					title="Open run in a new tab"
					aria-label="Open run in a new tab"
					variant="subtle"
					unifiedSize="xs"
					iconOnly
					startIcon={{ icon: ExternalLink }}
				/>
			{/if}
		</div>
	{/if}
{/snippet}

{#snippet dataRow(id: string, name: 'inputs' | 'result', value: unknown, owner = 'Step')}
	<FlowLogRow {id} isCollapsible {isCurrent} {isExpanded} {toggleExpanded} {select}>
		{#snippet label()}
			{#if name === 'inputs'}
				<ArrowDownToLine size={16} class="shrink-0 text-secondary" />
			{:else}
				<ArrowDownFromLine size={16} class="shrink-0 text-secondary" />
			{/if}
			<span class="text-primary">{owner} {name}</span>
		{/snippet}
		<div class="overflow-x-auto px-3 py-2">
			<ObjectViewer json={value} pureViewer={true} />
		</div>
	</FlowLogRow>
{/snippet}

{#snippet logs(content: string, jobId: string | undefined, status: LogStatus | undefined)}
	<LogViewer
		{content}
		jobId={isReplay ? undefined : jobId}
		onLogsResolved={(raw) => {
			if (jobId) resolvedLogs.set(jobId, raw)
		}}
		isLoading={false}
		noPadding
		download={false}
		noAutoScroll={status === 'Success'}
		expandOnly
		tag={undefined}
		noMaxH
		wrapperClass="overflow-hidden text-emphasis [&_pre]:max-h-80 [&_pre]:whitespace-pre-wrap [&_pre]:[overflow-wrap:anywhere]"
	/>
{/snippet}

{#if render}
	<ul class="min-w-0">
		<FlowLogRow
			id={`flow-${flowId}`}
			isCollapsible={level > 0}
			hideHeader={(level === 0 || isIteration) &&
				!showTimeline &&
				!showResultsInputs &&
				!flowInfo?.logs}
			{isCurrent}
			{isExpanded}
			{toggleExpanded}
			{select}
		>
			{#snippet label()}
				{@const progress = showTimeline && getStepProgress(rootJob, modules.length)}
				{#if showTimeline && !keptFlow}
					{@render statusIcon(getFlowStatus(rootJob), flowInfo?.hasErrors)}
				{/if}
				<span class="min-w-0 break-words">
					<span class={rootJob?.type ? 'text-tertiary' : 'text-secondary'}>
						{flowSummary || (level === 0 ? 'Flow' : 'Subflow')}
					</span>
					{#if showTimeline && keptFlow}
						{@render keptBadge()}
					{:else if progress}
						<span class="ml-1 font-normal text-secondary whitespace-nowrap">· {progress}</span>
					{/if}
				</span>
			{/snippet}

			{#snippet trailing()}
				{#if !keptFlow && timelineItems && showTimeline && timelineMin != undefined && timelineTotal}
					<FlowTimelineBar
						total={timelineTotal}
						min={timelineMin}
						items={[
							{
								started_at: rootJob?.started_at
									? new Date(rootJob.started_at).getTime()
									: undefined,
								duration_ms: rootJob?.['duration_ms'] ?? timelineTotal,
								id: flowId
							}
						]}
						now={timelineNow}
						showZoomButtons={level > 0 && isExpanded(`flow-${flowId}`)}
						onZoom={() => (useRelativeTimeline = !useRelativeTimeline)}
						zoom={useRelativeTimeline ? 'in' : 'out'}
						isJobFailure={(id) => isJobFailure(id)}
					/>
				{/if}
				{@render jobLink(flowInfo?.jobId)}
			{/snippet}

			{#if flowInfo?.logs}
				<div class="pr-1 pb-2 {level > 0 ? 'pl-4' : 'pl-3'}">
					{@render logs(flowInfo.logs, flowInfo.jobId, getFlowStatus(rootJob))}
				</div>
			{/if}

			<ul>
				{#if showResultsInputs && flowInfo?.inputs && Object.keys(flowInfo.inputs).length > 0}
					{@render dataRow(`flow-${flowId}-input`, 'inputs', flowInfo.inputs, scope)}
				{/if}

				{#each visibleModules as module (module.id)}
					{@const state = localModuleStates[module.id]}
					{@const status = state?.type}
					{@const kept = state?.job_id && keptSteps.has(module.id)}
					{@const isLeafStep = !hasSubflows(module)}
					{@const output = displayLogs(state?.job_id, state?.logs)}
					{@const hasData =
						showResultsInputs &&
						(state?.result !== undefined || Object.keys(state?.args ?? {}).length > 0)}
					{@const noOutput = isLeafStep && !output && !hasData}
					{@const empty = hasEmptySubflow(module.id, module.value.type)}
					{@const moduleItems = timelineItems?.[module.id]}
					{@const isLoop =
						module.value.type === 'forloopflow' || module.value.type === 'whileloopflow'}
					{@const kind = stepKind(module.value.type)}
					<FlowLogRow
						id={module.id}
						isCollapsible={!empty && !noOutput}
						{isCurrent}
						{isExpanded}
						{toggleExpanded}
						{select}
					>
						{#snippet label()}
							{#if !kept || status !== 'Success'}
								{@render statusIcon(
									interrupted(module.id) ? 'Canceled' : status,
									flowInfo?.parentsWithErrors?.has(module.id)
								)}
							{/if}
							<span
								class="min-w-0 break-words {status && status !== 'WaitingForPriorSteps'
									? 'text-tertiary'
									: 'text-secondary'}"
								title={kind}
							>
								{module.summary || kind}
								<span
									class="ml-1 inline-block max-w-full rounded bg-surface-secondary px-1 font-mono text-2xs font-normal text-secondary"
									>{module.id}</span
								>
								{#if kept}
									{@render keptBadge()}
								{/if}
								{#if empty}
									<span class="text-secondary font-normal">(empty loop)</span>
								{:else if noOutput && (status === 'Success' || status === 'Failure')}
									<span class="ml-1 text-secondary font-normal">No log messages</span>
								{/if}
							</span>
						{/snippet}

						{#snippet trailing()}
							{#if !empty && state?.flow_jobs && isLoop}
								{@const selected = state.selectedForloopIndex ?? 0}
								{@const selectedLabel = state.flow_jobs_labels?.[selected]}
								<div class="relative flex min-w-0 items-center gap-1 text-xs text-secondary">
									<FlowJobsMenu
										{keptSteps}
										moduleId={module.id}
										id={module.id}
										{onSelectedIteration}
										flowJobsSuccess={state.flow_jobs_success}
										flowJobsLabels={state.flow_jobs_labels}
										flowJobs={state.flow_jobs}
										{selected}
										selectedManually={state.selectedForLoopSetManually ?? false}
										showIcon={false}
									/>
									{#if module.value.type === 'forloopflow'}
										<span>/{state.iteration_total ?? 0}</span>
										{#if selectedLabel}
											<span class="truncate max-w-40" title={selectedLabel}>{selectedLabel}</span>
										{/if}
									{/if}
								</div>
							{/if}

							{#if timelineMin != undefined && timelineTotal && moduleItems && showTimeline}
								<FlowTimelineBar
									total={timelineTotal}
									min={timelineMin}
									items={moduleItems}
									now={timelineNow}
									onSelectIteration={(id) => {
										if (!isLoop) return
										const index = state?.flow_jobs?.indexOf(id)
										if (index !== undefined && index >= 0) {
											onSelectedIteration?.({ id, index, manuallySet: true, moduleId: module.id })
										}
									}}
									showIterations={state?.flow_jobs}
									selectedIndex={getSelectedIndex(module.id, moduleItems)}
									idToIterationIndex={(id) => state?.flow_jobs?.indexOf(id)}
									isJobFailure={(id) => isJobFailure(id, module.id)}
								/>
							{/if}
							{@render jobLink(isLeafStep ? state?.job_id : undefined)}
						{/snippet}

						{#if !empty}
							{@const subflows = getSubflows(module)}
							{@const branchChosen =
								module.value.type === 'branchone' ? (state?.branchChosen ?? 0) : undefined}
							{#each subflows as subflow, idx (subflow.flowId)}
								{@const subflowJob = getSubflowJob(module.id, idx, branchChosen, module.value.type)}
								{#if showTimeline || subflowJob}
									<FlowLogViewer
										modules={subflow.modules}
										{keptSteps}
										{localModuleStates}
										rootJob={subflowJob}
										{expandedRows}
										{allExpanded}
										{showResultsInputs}
										{toggleExpanded}
										{workspaceId}
										{render}
										level={level + 1}
										flowId={subflow.flowId}
										flowSummary={subflow.label}
										isIteration={isLoop}
										{onSelectedIteration}
										{currentId}
										{showSystemLogs}
										{resolvedLogs}
										{select}
										{timelineNow}
										{timelineMin}
										{timelineTotal}
										{timelineItems}
										{showTimeline}
									/>
								{/if}
							{:else}
								{#if showResultsInputs && isLeafStep && state?.args && Object.keys(state.args).length > 0}
									{@render dataRow(`${module.id}-input`, 'inputs', state.args)}
								{/if}

								{#if output}
									{@const logId = `${module.id}-logs`}
									<div
										class={twMerge(
											'mb-1 rounded-md pl-4 pr-1 py-0.5',
											isCurrent(logId) ? 'bg-surface-accent-selected' : ''
										)}
										role="treeitem"
										aria-selected={isCurrent(logId)}
										tabindex="-1"
										data-nav-id={logId}
										onfocus={() => select(logId)}
									>
										{@render logs(output, state?.job_id, status)}
									</div>
								{/if}

								{#if showResultsInputs && isLeafStep && state?.result !== undefined && (status === 'Success' || status === 'Failure')}
									{@render dataRow(`${module.id}-result`, 'result', state.result)}
								{/if}
							{/each}
						{/if}
					</FlowLogRow>
				{:else}
					{#if level === 0 && !flowInfo?.logs}
						<li class="px-3 py-2 text-xs text-secondary"
							>{rootJob?.type === 'QueuedJob' ? 'Waiting for logs…' : 'No logs available'}</li
						>
					{/if}
				{/each}

				{#if showResultsInputs && flowInfo?.result !== undefined && rootJob?.type === 'CompletedJob'}
					{@render dataRow(`flow-${flowId}-result`, 'result', flowInfo.result, scope)}
				{/if}
			</ul>
		</FlowLogRow>
	</ul>
{/if}
