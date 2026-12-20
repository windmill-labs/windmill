<script lang="ts">
	import { JobService, type Job } from '$lib/gen'
	import {
		displayDate,
		truncateRev,
		truncateHash,
		isJobResolvable,
		MAX_RESOLUTION_NOTE_LEN
	} from '$lib/utils'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { sendUserToast } from '$lib/toast'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { enterpriseLicense, userStore } from '$lib/stores'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import {
		ExternalLink,
		ListFilter,
		ChevronDown,
		Share2,
		Link,
		Copy,
		CircleCheck,
		Undo2
	} from 'lucide-svelte'
	import JobStatus from '$lib/components/JobStatus.svelte'
	import JobStatusIcon from '$lib/components/runs/JobStatusIcon.svelte'
	import RunBadges from '$lib/components/runs/RunBadges.svelte'
	import ErrorHandlerRunLine from './ErrorHandlerRunLine.svelte'
	import WorkerHostname from '$lib/components/WorkerHostname.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import {
		fieldConfigs,
		getRelevantFields,
		getTriggerInfo,
		isFlowVersionHash,
		type FieldConfig
	} from './JobDetailFieldConfig'
	import { isMintedDraftPath } from '$lib/itemPath'
	import { slide } from 'svelte/transition'
	import { twMerge } from 'tailwind-merge'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { resource } from 'runed'
	import { onDestroy } from 'svelte'
	import TestRunBadge from './TestRunBadge.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()

	interface Props {
		job: Job
		displayPersistentScriptDefinition?: boolean
		openPersistentScriptDrawer?: () => void
		concurrencyKey?: string
		/** When the job was first due, if its concurrency limit held it back. */
		concurrencyDeferredFrom?: string
		/** When its concurrency limit let in the job it had held back. */
		concurrencyReleasedAt?: string
		/** Why the step the flow is at has not started. */
		stepWaiting?: 'sleep' | 'concurrency' | 'suspended'
		compact?: boolean
		extraCompact?: boolean
		onFilterByConcurrencyKey?: (key: string) => void
		onFilterByWorker?: (worker: string) => void
		showScriptHashInBadges?: boolean
		/** Lets a surrounding list refetch, since it holds its own copy of the job. */
		onResolutionChanged?: () => void
	}

	let {
		job,
		displayPersistentScriptDefinition = false,
		openPersistentScriptDrawer,
		concurrencyKey,
		concurrencyDeferredFrom,
		concurrencyReleasedAt,
		stepWaiting,
		compact = false,
		extraCompact = false,
		onFilterByConcurrencyKey,
		onFilterByWorker,
		showScriptHashInBadges = false,
		onResolutionChanged
	}: Props = $props()

	let heldByConcurrency = $derived(!!concurrencyDeferredFrom && !concurrencyReleasedAt)

	// Handlers are pushed only after the failed run's completion commits, a scheduled run's
	// schedule handler before its workspace one, and no stream announces them, so the list is
	// reread shortly after completion even once one is listed. A listed handler's own progress
	// comes from its job update stream (ErrorHandlerRunLine).
	const HANDLER_APPEAR_MS = 15_000
	// runed runs onCleanup only when the next fetch starts, never on destroy, so the timer
	// is also cleared here, and a fetch still in flight at destroy must not start a new one.
	let handlerPoll: ReturnType<typeof setTimeout> | undefined
	let destroyed = false
	onDestroy(() => {
		destroyed = true
		clearTimeout(handlerPoll)
	})
	// Only these runs get a workspace or schedule error handler (apply_completed_job_error_handlers),
	// so previews and flow steps, which this header also draws, send no request. A scheduled
	// run's last native retry attempt has a parent but is the one its schedule handler is
	// pushed for.
	const HANDLER_PARENT_KINDS: Job['job_kind'][] = ['script', 'script_hub', 'flow', 'singlestepflow']
	const handlerRuns = resource(
		() =>
			!extraCompact &&
			'success' in job &&
			!job.success &&
			(!job.parent_job || (!!job.schedule_path && !job.is_flow_step)) &&
			HANDLER_PARENT_KINDS.includes(job.job_kind)
				? job.id
				: undefined,
		async (id, _prev, { onCleanup, signal }) => {
			if (!id) return []
			const workspace = job.workspace_id ?? $operatingWorkspace ?? ''
			const completedAt = 'completed_at' in job ? job.completed_at : undefined
			const runs = await JobService.listJobs({
				workspace,
				parentJob: id,
				createdBy: 'error_handler,schedule_error_handler',
				perPage: 10
			})
			// runed stores whatever a superseded fetch returns, which would replace the handlers
			// of the run now shown; an AbortError is the one outcome it drops.
			if (signal.aborted) throw new DOMException('Superseded', 'AbortError')
			const sinceCompletion = completedAt
				? Date.now() - new Date(completedAt).getTime()
				: Number.POSITIVE_INFINITY
			if (!destroyed && sinceCompletion < HANDLER_APPEAR_MS) {
				const timeout = setTimeout(() => handlerRuns.refetch(), 2000)
				handlerPoll = timeout
				onCleanup(() => clearTimeout(timeout))
			}
			return runs
		}
	)
	// The resource keeps its last value when a later fetch fails, so it can hold another run's
	// handlers after `job` changes.
	let shownHandlerRuns = $derived(
		(handlerRuns.current ?? []).filter((run) => run.parent_job === job.id)
	)

	let togglingResolution = $state(false)

	let resolutionNote = $state('')

	// `job` comes from a $state holder in every caller, so writing the resolution back
	// onto it is what refreshes the status badge without a refetch.
	/// Returns whether the resolution was applied, so the popover only closes on success and a
	/// rejected note stays on screen to be corrected.
	async function setResolution(resolve: boolean, note?: string): Promise<boolean> {
		if (!isJobResolvable(job)) return false
		// Count code points, matching the server. A native `maxlength` counts UTF-16 units and
		// would cut a note of astral characters at half the length the API actually accepts.
		if (note !== undefined && [...note].length > MAX_RESOLUTION_NOTE_LEN) {
			sendUserToast(`Note cannot exceed ${MAX_RESOLUTION_NOTE_LEN} characters`, true)
			return false
		}
		togglingResolution = true
		try {
			const workspace = job.workspace_id ?? $operatingWorkspace ?? ''
			const affected = resolve
				? await JobService.resolveCompletedJobs({
						workspace,
						requestBody: { job_ids: [job.id], note: note || undefined }
					})
				: await JobService.unresolveCompletedJobs({ workspace, requestBody: { job_ids: [job.id] } })
			if (affected.length === 0) {
				sendUserToast('Could not change the resolution of this run', true)
				return false
			}
			// Mirror what the server actually persisted: attribution and notes are EE-only, so
			// claiming them in CE would show "resolved by X" until the next refetch dropped it.
			job.resolved = resolve
			job.resolved_automatically = false
			job.resolved_by =
				resolve && $enterpriseLicense ? ($userStore?.username ?? undefined) : undefined
			job.resolution_note = resolve && $enterpriseLicense ? note || undefined : undefined
			resolutionNote = ''
			onResolutionChanged?.()
			return true
		} finally {
			togglingResolution = false
		}
	}

	// Get adaptive field configuration based on job type
	const relevantFields = $derived(() => getRelevantFields(job))
	const triggerInfo = $derived(() => getTriggerInfo(job))
	const tagInDetails = $derived(
		compact &&
			job?.type === 'CompletedJob' &&
			job.tag === 'flow' &&
			(job.job_kind === 'flow' || job.job_kind === 'flowpreview')
	)

	// Expansion state for compact modes
	let isExpanded = $state(false)

	// Grid now uses auto-fit for smart responsive layout

	/**
	 * Renders the value for a field configuration
	 */
	function renderFieldValue(config: FieldConfig, job: Job): string {
		switch (config.field) {
			case 'created_at':
				return 'Received'
			case 'started_at':
				return 'Started'
			case 'trigger_info':
				return triggerInfo()?.type || 'Trigger'
			case 'run_id':
				return 'Run ID'
			default:
				return config.label
		}
	}

	/**
	 * Gets the raw value for a field (without truncation)
	 */
	function getFullValue(config: FieldConfig, job: Job): string {
		const value = config.getValue(job)
		if (!value) return 'no value'
		return value
	}

	/**
	 * Gets the truncated display value for a field
	 */
	function getTruncatedValue(config: FieldConfig, job: Job, compact: boolean = false): string {
		const fullValue = getFullValue(config, job)
		if (fullValue === 'no value') return fullValue

		switch (config.field) {
			case 'run_id':
				return truncateRev(fullValue, 8)
			case 'script_hash':
				// truncateHash drops leading digits of a decimal version id; skip it.
				return isFlowVersionHash(job) ? fullValue.toString() : truncateHash(fullValue.toString())
			case 'parent_job':
				return truncateRev(fullValue, 6)
			case 'memory_peak':
				// For memory, only show the display part (before the |)
				return fullValue.split('|')[0] || fullValue
			default:
				return fullValue
		}
	}

	/**
	 * Gets the display value for a field
	 */
	function getDisplayValue(config: FieldConfig, job: Job): string {
		return getTruncatedValue(config, job, compact)
	}

	/**
	 * Checks if a field should show time ago format
	 */
	function shouldShowTimeAgo(config: FieldConfig, job: Job): boolean {
		return config.field === 'created_at' && job['success'] == undefined
	}

	function getJobKindDisplayName(job: Job): string {
		return job.script_path
			? job.script_path
			: job.job_kind === 'dependencies'
				? 'lock dependencies'
				: job.job_kind === 'flowdependencies'
					? 'flow dependencies'
					: job.job_kind === 'appdependencies'
						? 'app dependencies'
						: job.job_kind === 'deploymentcallback'
							? 'deployment callback'
							: job.job_kind === 'identity'
								? 'Identity job'
								: job.job_kind === 'script_hub'
									? 'Script from hub'
									: job.job_kind === 'aiagent'
										? 'AI Agent'
										: job.job_kind || 'Unknown job type'
	}
</script>

{#snippet jobLink(prefix: string, id: string)}
	<span class="whitespace-nowrap flex items-center gap-1" title={id}>
		{prefix}
		<a
			href={`/run/${id}?workspace=${$operatingWorkspace}`}
			target="_blank"
			rel="noopener noreferrer"
			class="flex items-center gap-1"
		>
			{truncateRev(id, 6)}
			<ExternalLink size={12} class="flex-shrink-0" />
		</a>
	</span>
{/snippet}

{#snippet fieldValueRenderer(config, job, displayValue, fullValue, href)}
	{#if config.field === 'created_at'}
		<Tooltip small>
			{#snippet text()}{job?.created_at}{/snippet}
			<span class="whitespace-nowrap">
				{#if shouldShowTimeAgo(config, job)}
					<TimeAgo date={job.created_at ?? ''} />
				{:else}
					{displayDate(job.created_at ?? '')}
				{/if}
			</span>
		</Tooltip>
	{:else if config.field === 'started_at' && 'started_at' in job}
		<Tooltip small>
			{#snippet text()}{job?.started_at}{/snippet}
			<span class="whitespace-nowrap">
				<TimeAgo agoOnlyIfRecent date={job.started_at ?? ''} />
			</span>
		</Tooltip>
	{:else if config.field === 'worker'}
		<span>
			{#if displayValue === 'no value'}
				{displayValue}
			{:else if onFilterByWorker}
				<Tooltip>
					{#snippet text()}
						This job was run on worker:
						<Button
							variant="subtle"
							unifiedSize="xs"
							endIcon={{ icon: ListFilter }}
							onClick={() => job?.worker && onFilterByWorker?.(job.worker)}
							wrapperClasses="w-fit"
						>
							{job?.worker}
						</Button>
						<br />
						<WorkerHostname worker={job.worker!} minTs={job?.['created_at']} />
					{/snippet}
					<button
						onclick={() => job?.worker && onFilterByWorker?.(job.worker)}
						class="flex items-center gap-1 font-normal"
					>
						{displayValue}
						<ExternalLink size={12} class="flex-shrink-0" />
					</button>
				</Tooltip>
			{:else}
				<Tooltip>
					{#snippet text()}
						This job was run on worker:
						<a href={`/runs/?job_kinds=all&worker=${job?.worker}`}>
							{job?.worker}
						</a>
						<br />
						<WorkerHostname worker={job.worker!} minTs={job?.['created_at']} />
					{/snippet}
					<a
						href={`/runs/?job_kinds=all&worker=${job?.worker}`}
						target="_blank"
						rel="noopener noreferrer"
						class="flex items-center gap-1 text-primary"
					>
						<span class="truncate flex-shrink min-w-0">{displayValue}</span>
						<ExternalLink size={12} class="flex-shrink-0" />
					</a>
				</Tooltip>
			{/if}
		</span>
	{:else if config.field === 'token' && href && job.token_owner}
		<Tooltip small>
			{#snippet text()}Owned by {job.token_owner}{/snippet}
			<a
				{href}
				target="_blank"
				rel="noopener noreferrer"
				class="flex items-center gap-1 min-w-0 text-primary"
			>
				<span class="truncate flex-shrink min-w-0">{displayValue}</span>
				<ExternalLink size={12} class="flex-shrink-0" />
			</a>
		</Tooltip>
	{:else if config.field === 'memory_peak'}
		{@const memoryParts = fullValue.split('|')}
		{@const displayMem = memoryParts[0] || fullValue}
		{@const tooltipMem = memoryParts[1] || fullValue}
		<Tooltip small>
			{#snippet text()}{tooltipMem}{/snippet}
			<span>{displayMem}</span>
		</Tooltip>
	{:else if config.field === 'parent_job' && job.parent_job}
		{@render jobLink(job.is_flow_step ? 'Step of flow' : 'Triggered by', job.parent_job)}
	{:else if config.field === 'trigger_info' && job.trigger_kind === 'job' && job.trigger_path}
		{@render jobLink('Job', job.trigger_path)}
	{:else if config.field === 'run_id'}
		<div class="flex items-center gap-2 whitespace-nowrap">
			<span title={fullValue}>{displayValue}</span>
			<DropdownV2
				size="xs"
				items={[
					{
						displayName: 'Copy URL',
						icon: Link,
						action: () =>
							navigator.clipboard.writeText(
								`${window.location.origin}/run/${job.id}?workspace=${job.workspace_id}`
							)
					},
					{
						displayName: 'Copy Job ID',
						icon: Copy,
						action: () => navigator.clipboard.writeText(job.id)
					}
				]}
				class="-my-2"
			>
				{#snippet buttonReplacement()}
					<Button
						variant="subtle"
						unifiedSize="xs"
						startIcon={{ icon: Share2 }}
						iconOnly
						btnClasses="bg-transparent"
					/>
				{/snippet}
			</DropdownV2>
		</div>
	{:else if config.field === 'trigger_info'}
		{@const triggerInfoText =
			displayValue + (triggerInfo()?.detail ? `: ${triggerInfo()?.detail}` : '')}
		{@const TriggerIcon = triggerInfo()?.icon}
		{#if href}
			<a
				{href}
				target="_blank"
				rel="noopener noreferrer"
				class="flex items-center gap-1 min-w-0 text-primary"
				title={triggerInfoText}
			>
				{#if TriggerIcon}<TriggerIcon size={12} class="flex-shrink-0" />{/if}
				<span class="truncate flex-shrink min-w-0">{triggerInfo()?.detail ?? displayValue}</span>
				<ExternalLink size={12} class="flex-shrink-0" />
			</a>
		{:else}
			<span class="flex items-center gap-1 min-w-0" title={triggerInfoText}>
				{#if TriggerIcon}<TriggerIcon size={12} class="flex-shrink-0" />{/if}
				<span class="truncate">{triggerInfo()?.detail ?? displayValue}</span>
			</span>
		{/if}
	{:else if href}
		<a
			{href}
			target="_blank"
			rel="noopener noreferrer"
			class="flex items-center gap-1 min-w-0 text-primary"
			title={config.field === 'script_hash'
				? `${
						job.job_kind === 'appdependencies'
							? 'App version'
							: isFlowVersionHash(job)
								? 'Flow version'
								: 'Script hash'
					}: ${fullValue}`
				: fullValue}
		>
			<span class="truncate flex-shrink min-w-0">{displayValue}</span>
			<ExternalLink size={12} class="flex-shrink-0" />
		</a>
	{:else}
		<div title={fullValue} class="truncate">{displayValue}</div>
	{/if}
{/snippet}

{#if extraCompact}
	<!-- Extra compact variant: only status, ID and expandable chevron -->
	<div class="min-w-0 w-full">
		<div class="flex flex-wrap justify-between items-center gap-1">
			<div class="flex flex-wrap gap-1 items-center flex-1">
				{#if job}
					<TestRunBadge {job} />
					<JobStatus {job} {heldByConcurrency} {stepWaiting} />
					<div class="flex items-baseline gap-1 text-xs">
						<span class="text-primary flex-shrink-0">Job ID</span>
						<span class="text-primary">
							<a
								href={`/run/${job.id}?workspace=${job.workspace_id}`}
								target="_blank"
								rel="noopener noreferrer"
								class="-my-1 flex min-w-0 items-center gap-1 py-1"
								aria-label="Open job {job.id} in a new tab"
							>
								<span class="truncate flex-shrink min-w-0">{truncateRev(job.id, 8)}</span>
								<ExternalLink size={10} class="flex-shrink-0" />
							</a>
						</span>
					</div>
				{/if}
			</div>
			<!-- Expansion toggle -->
			{#if relevantFields().filter((f) => f.field !== 'run_id' && f.field !== 'created_at').length > 0}
				<Button
					variant="subtle"
					unifiedSize="sm"
					onClick={() => (isExpanded = !isExpanded)}
					title={isExpanded ? 'Show less' : 'Show more details'}
					iconOnly
					startIcon={{
						icon: ChevronDown,
						classes: isExpanded ? 'transform rotate-180 transition-transform' : ''
					}}
				/>
			{/if}
		</div>

		<!-- Expanded content for extra compact -->
		{#if isExpanded}
			{@const expandedFields = relevantFields()
				.filter((f) => f.field !== 'run_id' && f.field !== 'created_at')
				.slice(0, 3)}
			<div
				class="mt-1 rounded-md border bg-surface-tertiary px-3 pb-2"
				transition:slide={{ duration: 150 }}
			>
				<div class="flex flex-col gap-y-1 text-xs pt-2">
					{#each expandedFields as config}
						{@const displayValue = getDisplayValue(config, job)}
						{@const fullValue = getFullValue(config, job)}
						{@const href = config.getHref?.(job, $operatingWorkspace || '')}

						<div class="flex items-baseline gap-1 text-xs">
							<span class="text-secondary flex-shrink-0">{config.label}</span>
							<span
								class:text-primary={displayValue !== 'no value'}
								class:text-secondary={displayValue === 'no value'}
								class="min-w-0 flex-1"
							>
								<div class:truncate={config.field !== 'created_by'}>
									{@render fieldValueRenderer(config, job, displayValue, fullValue, href)}
								</div>
							</span>
						</div>
					{/each}
				</div>
			</div>
		{/if}
	</div>
{:else}
	<div
		class={twMerge(
			'rounded-md border overflow-auto w-full flex',
			compact ? 'flex-col' : 'bg-border-light flex-wrap items-stretch gap-y-[1px] gap-x-[1px]'
		)}
	>
		<!-- Top section: Title with Status Dot and Badges Below -->
		<div
			class={twMerge(
				compact ? 'px-3 py-2 sm:px-4 sm:py-3 min-w-0 grow' : 'py-6 px-8 flex items-center min-w-0 grow',
				'bg-surface-tertiary'
			)}
			style={compact ? '' : 'flex: 1 1 min-content;'}
		>
			{#if job}
				<!-- Header with status icon and two-row title/badges section -->
				<!-- Wraps so the resolve button does not widen the card's min-content basis, which
				     would push the metadata grid beside it down to one column. -->
				<div class="flex flex-wrap items-center gap-3 min-w-0 grow">
					<!-- Status icon -->
					<div class="flex-shrink-0">
						<JobStatusIcon {job} roundedFull {heldByConcurrency} {stepWaiting} />
					</div>

					<!-- Two-row section: title on top, badges on bottom -->
					<div class="flex min-w-0 flex-1 flex-col gap-1 {compact ? 'basis-36' : ''}">
						<!-- Title row -->
						<div class="min-w-0 grow">
							{#if job.script_path && (job.job_kind === 'script' || job.job_kind === 'flow' || job.job_kind === 'singlestepflow' || job.job_kind === 'flowpreview')}
								{@const draft =
									job.job_kind === 'flowpreview' && isMintedDraftPath(job.script_path)}
								{@const viewHref = fieldConfigs.script_path.getHref?.(
									job,
									$operatingWorkspace || ''
								)}
								<a
									href={viewHref}
									target="_blank"
									rel="noopener noreferrer"
									class="text-emphasis {compact
										? 'text-xs'
										: 'text-lg'} font-semibold flex items-center gap-1"
								>
									<span class="truncate" title={job.script_path}
										>{draft ? 'Flow draft' : job.script_path}</span
									>
									<ExternalLink size={14} class="flex-shrink-0" />
								</a>
							{:else}
								{@const displayName = getJobKindDisplayName(job)}
								<div
									class="text-emphasis {compact ? 'text-xs' : 'text-lg'} font-semibold truncate"
									title={displayName}>{displayName}</div
								>
							{/if}
						</div>

						<!-- Badges row -->

						<!-- Job Status -->
						<div class="flex items-baseline flex-wrap gap-x-2 gap-y-1">
							<TestRunBadge {job} />
							<JobStatus {job} {heldByConcurrency} {stepWaiting} />

							<RunBadges
								{job}
								{displayPersistentScriptDefinition}
								{openPersistentScriptDrawer}
								{concurrencyKey}
								{concurrencyDeferredFrom}
								{concurrencyReleasedAt}
								{onFilterByConcurrencyKey}
								showScriptHash={showScriptHashInBadges}
								showTag={!tagInDetails}
								large={false}
							/>
						</div>

						{#each shownHandlerRuns as run (run.id)}
							<ErrorHandlerRunLine
								{run}
								workspace={run.workspace_id ?? $operatingWorkspace ?? ''}
								{compact}
							/>
						{/each}
					</div>

					{#if isJobResolvable(job) && $roleCaps.code}
						<div class="flex-shrink-0">
							{#if job.resolved}
								<Button
									unifiedSize="sm"
									variant="default"
									startIcon={{ icon: Undo2 }}
									disabled={togglingResolution}
									onClick={() => setResolution(false)}
									title="Show this run as unhandled again"
								>
									Unresolve
								</Button>
							{:else}
								<Popover
									placement="bottom-start"
									usePointerDownOutside
									disabled={togglingResolution}
									triggerAttrs={{ 'aria-label': 'Mark resolved', title: 'Mark this run as handled' }}
									class="flex h-7 shrink-0 items-center gap-2 rounded-md border border-light px-2 text-xs text-primary hover:bg-surface-hover"
								>
									{#snippet trigger()}
										<CircleCheck size={16} />
										<span class={compact ? 'hidden sm:inline' : ''}>Mark resolved</span>
									{/snippet}
									{#snippet content({ close })}
										<div class="flex w-80 max-w-[calc(100vw-2rem)] flex-col gap-2 p-3">
											<p class="text-xs text-secondary">
												Resolving keeps the run's status but marks it as handled in the runs list.
											</p>
											<TextInput
												bind:value={resolutionNote}
												inputProps={{
													placeholder: $enterpriseLicense
														? 'Why is this handled? (optional)'
														: 'Notes and attribution require ee',
													disabled: !$enterpriseLicense
												}}
												size="sm"
											/>
											<div class="flex flex-row justify-end gap-2">
												<Button unifiedSize="sm" variant="subtle" onClick={close}>Cancel</Button>
												<Button
													unifiedSize="sm"
													variant="accent"
													disabled={togglingResolution}
													onClick={async () => {
														if (await setResolution(true, resolutionNote)) close()
													}}
												>
													Mark resolved
												</Button>
											</div>
										</div>
									{/snippet}
								</Popover>
							{/if}
						</div>
					{/if}
				</div>
			{/if}
		</div>

		<!-- Bottom section: Adaptive Metadata in single grid layout -->
		{#if !compact}
			{@const fields = relevantFields()}
			<div class="bg-surface flex items-center" style="flex: 2 1 100px; min-width: 350px;">
				<div
					class="grid gap-x-12 gap-y-1.5 w-full h-full px-8 py-4 bg-surface-secondary/30"
					style="grid-template-columns: repeat(auto-fit, minmax(280px, 1fr));"
				>
					{#if job}
						{#each fields as config}
							{@const displayValue = getDisplayValue(config, job)}
							{@const fullValue = getFullValue(config, job)}
							{@const href = config.getHref?.(job, $operatingWorkspace || '')}

							<div class="flex items-baseline gap-3 text-xs">
								<span class="text-secondary min-w-[110px] flex-shrink-0">
									{config.label}
								</span>
								<span
									class:text-primary={displayValue !== 'no value'}
									class:text-secondary={displayValue === 'no value'}
									class="min-w-0 flex-1"
								>
									<div class:truncate={config.field !== 'created_by'}>
										{@render fieldValueRenderer(config, job, displayValue, fullValue, href)}
									</div>
								</span>
							</div>
						{/each}
					{/if}
				</div>
			</div>
		{:else}
			{@const fields = relevantFields().filter((f) => f.field !== 'run_id')}
			{@const hasDetails = tagInDetails || fields.length > 1}
			<div class="px-3 py-2 sm:px-4 bg-surface-secondary/30 border-t">
				<div
					class="flex flex-wrap justify-between items-start gap-x-4 gap-y-1 text-xs text-primary font-normal"
				>
					<div class="flex flex-wrap gap-y-2 gap-x-6 flex-1 items-center">
						{#if job}
							<div class="{isExpanded || !hasDetails || !fields.length ? 'flex' : 'hidden sm:flex'} items-baseline gap-1 text-xs">
								<span class="text-primary flex-shrink-0">Job ID</span>
								<span class="text-primary">
									<a
										href={`/run/${job.id}?workspace=${job.workspace_id}`}
										target="_blank"
										rel="noopener noreferrer"
										class="-my-1 flex min-w-0 items-center gap-1 py-1"
										aria-label="Open job {job.id} in a new tab"
									>
										<span class="truncate flex-shrink min-w-0">{truncateRev(job.id, 8)}</span>
										<ExternalLink size={12} class="flex-shrink-0" />
									</a>
								</span>
							</div>

							{#each fields.slice(0, 1) as config (config.field)}
								{@const displayValue = getDisplayValue(config, job)}
								{@const fullValue = getFullValue(config, job)}
								{@const href = config.getHref?.(job, $operatingWorkspace || '')}

								<!-- Field -->
								<div class="flex items-baseline gap-1 text-xs min-w-0">
									<span class="text-secondary flex-shrink-0">{config.label}</span>
									<span
										class:text-primary={displayValue !== 'no value'}
										class:text-secondary={displayValue === 'no value'}
										class="min-w-0 flex-1"
									>
										<div class:truncate={config.field !== 'created_by'} title={fullValue}>
											{@render fieldValueRenderer(config, job, displayValue, fullValue, href)}
										</div>
									</span>
								</div>
							{/each}
						{/if}
					</div>

					<!-- Expansion button for compact mode -->
					{#if hasDetails}
						<Button
							variant="subtle"
							unifiedSize="sm"
							onclick={() => (isExpanded = !isExpanded)}
							title="More details"
							aria-label="More details"
							aria-expanded={isExpanded}
							wrapperClasses="-my-1.5"
						>
							<span class="hidden sm:inline">More details</span>
							<ChevronDown
								size={14}
								class={isExpanded ? 'transform rotate-180 transition-transform' : ''}
							/>
						</Button>
					{/if}
				</div>

				<!-- Expanded content for compact mode -->
				{#if isExpanded && hasDetails}
					<!-- Show remaining fields in single column -->
					<div class="mt-2 pt-2 border-t" transition:slide={{ duration: 150 }}>
						<div class="flex flex-col gap-y-1">
							{#if tagInDetails}
								<div class="flex items-baseline gap-3 text-xs">
									<span class="text-secondary min-w-[110px] flex-shrink-0">Worker tag</span>
									<span class="text-primary">{job?.tag}</span>
								</div>
							{/if}
							{#each fields.slice(1) as config}
								{@const displayValue = getDisplayValue(config, job)}
								{@const fullValue = getFullValue(config, job)}
								{@const href = config.getHref?.(job, $operatingWorkspace || '')}

								<div class="flex items-baseline gap-3 text-xs">
									<span class="text-secondary min-w-[110px] flex-shrink-0">
										{#if config.field === 'created_at'}
											{renderFieldValue(config, job)}
										{:else}
											{config.label}
										{/if}
									</span>
									<span
										class:text-primary={displayValue !== 'no value'}
										class:text-secondary={displayValue === 'no value'}
										class="min-w-0 flex-1"
									>
										<div
											class:truncate={config.field !== 'created_by'}
											class:truncate-start={config.field === 'created_by'}
											title={fullValue}
										>
											{@render fieldValueRenderer(config, job, displayValue, fullValue, href)}
										</div>
									</span>
								</div>
							{/each}
						</div>
					</div>
				{/if}
			</div>
		{/if}
	</div>
{/if}

<style>
	.truncate-start {
		overflow: hidden;
		white-space: nowrap;
		direction: rtl;
		text-align: left;
	}

	.truncate-start > * {
		direction: ltr;
	}
</style>
