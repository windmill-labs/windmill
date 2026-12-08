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
	import WorkerHostname from '$lib/components/WorkerHostname.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import {
		getRelevantFields,
		getTriggerInfo,
		isFlowVersionHash,
		type FieldConfig
	} from './JobDetailFieldConfig'
	import { flowPathToHref } from '$lib/scripts'
	import { agentRunHref } from '$lib/components/flows/conversations/agentEditorChat'
	import { slide } from 'svelte/transition'
	import { twMerge } from 'tailwind-merge'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { resource } from 'runed'
	import { onDestroy } from 'svelte'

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
		stepWaiting?: 'sleep' | 'concurrency'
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
	// schedule handler before its workspace one, so a read can come before some exist: keep
	// reading shortly after completion even once one is listed, and while a listed one has not
	// finished, bounded so a handler no worker picks up does not keep the page polling.
	const HANDLER_APPEAR_MS = 15_000
	const HANDLER_FINISH_MS = 10 * 60_000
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
			const unfinished = runs.some((r) => !('success' in r))
			if (
				!destroyed &&
				((unfinished && sinceCompletion < HANDLER_FINISH_MS) || sinceCompletion < HANDLER_APPEAR_MS)
			) {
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

	function handlerRunStatus(run: Job): string {
		if (run.canceled) return 'Canceled'
		if (!('success' in run)) return run.running ? 'Running' : 'Waiting to start'
		return run.success ? 'Ran, succeeded' : 'Ran, failed'
	}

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
		<span class="whitespace-nowrap flex items-center gap-1" title={fullValue}>
			{#if job.is_flow_step}
				Step of flow
			{:else}
				Triggered by
			{/if}
			<a
				href={`/run/${job.parent_job}?workspace=${$operatingWorkspace}`}
				target="_blank"
				rel="noopener noreferrer"
				class="flex items-center gap-1"
			>
				{displayValue}
				<ExternalLink size={12} class="flex-shrink-0" />
			</a>
		</span>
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
	<div class="rounded-md border bg-surface-tertiary overflow-auto w-full">
		<div class="flex flex-row flex-wrap justify-between items-center gap-x-4 py-2 px-3">
			<div class="flex flex-row flex-wrap gap-2 items-center flex-1">
				{#if job}
					<JobStatus {job} {heldByConcurrency} {stepWaiting} />
					<div class="flex items-baseline gap-1 text-xs">
						<span class="text-secondary flex-shrink-0">Job ID</span>
						<span class="text-primary">
							<a
								href={`/run/${job.id}?workspace=${job.workspace_id}`}
								target="_blank"
								rel="noopener noreferrer"
								class="flex items-center gap-1 min-w-0"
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
				class="px-3 pb-2 border-t border-surface-secondary/30 bg-surface"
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
				compact ? 'py-3 px-4 min-w-0 grow' : 'py-6 px-8 flex items-center min-w-0 grow',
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
					<div class="flex flex-col gap-1 flex-1 min-w-0">
						<!-- Title row -->
						<div class="min-w-0 grow">
							{#if job.script_path && (job.job_kind === 'script' || job.job_kind === 'flow' || job.job_kind === 'singlestepflow' || job.job_kind === 'flowpreview')}
								{@const stem = job.job_kind === 'script' ? 'scripts' : 'flows'}
								{@const isScript = job.job_kind === 'script'}
								{@const viewHref = isScript
									? `/${stem}/get/${job?.script_hash}`
									: (agentRunHref(job, $operatingWorkspace) ??
										flowPathToHref(job?.script_path ?? ''))}
								<a
									href={viewHref}
									target="_blank"
									rel="noopener noreferrer"
									class="text-emphasis {compact
										? 'text-xs'
										: 'text-lg'} font-semibold flex items-center gap-1"
								>
									<span class="truncate" title={job.script_path}>{job.script_path}</span>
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
								large={false}
							/>
						</div>

						{#each shownHandlerRuns as run (run.id)}
							<a
								href={`/run/${run.id}?workspace=${run.workspace_id ?? $operatingWorkspace}`}
								target="_blank"
								rel="noopener noreferrer"
								class="flex items-center gap-2 min-w-0 mt-1 text-xs text-primary w-fit max-w-full"
								title={`${handlerRunStatus(run)}. Open the error handler's run`}
							>
								<JobStatusIcon job={run} />
								<span class="text-secondary flex-shrink-0">
									{run.created_by === 'schedule_error_handler'
										? 'Schedule error handler triggered'
										: 'Error handler triggered'}
								</span>
								<!-- The title side is sized to its min-content, where a truncated path counts
								     as nothing, so it truncates only where the panel's width is fixed. -->
								<span class={compact ? 'truncate' : 'whitespace-nowrap'}
									>{run.script_path ?? handlerRunStatus(run)}</span
								>
								<ExternalLink size={12} class="flex-shrink-0" />
							</a>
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
								<Popover placement="bottom-start" usePointerDownOutside>
									{#snippet trigger()}
										<Button
											unifiedSize="sm"
											variant="default"
											startIcon={{ icon: CircleCheck }}
											btnClasses="!bg-green-100 !text-green-800 hover:!bg-green-200 !border-green-300 dark:!bg-green-700/40 dark:!text-green-100 dark:hover:!bg-green-700/60 dark:!border-green-700"
											nonCaptureEvent
											title="Mark this run as handled"
										>
											Mark resolved
										</Button>
									{/snippet}
									{#snippet content({ close })}
										<div class="p-3 flex flex-col gap-2 w-80">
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
			<!-- Compact version: Job ID prominently displayed + adaptive fields + expansion -->
			{@const fields = relevantFields()
				.filter((f) => f.field !== 'run_id')
				.slice(0, 1)}
			<!-- Exclude run_id since we show it separately, limit to 2 other fields -->
			{@const additionalFieldsCount = relevantFields().length - fields.length - 1}
			<!-- -1 for run_id -->
			<div class="px-4 py-2 bg-surface-secondary/30 border-t">
				<div
					class="flex flex-wrap justify-between items-start gap-x-4 gap-y-1 text-xs text-primary font-normal"
				>
					<div class="flex flex-wrap gap-y-2 gap-x-6 flex-1 items-center">
						{#if job}
							<!-- Always show Job ID prominently in compact mode -->
							<div class="flex items-baseline gap-1 text-xs">
								<span class="text-secondary flex-shrink-0">Job ID</span>
								<span class="text-primary">
									<a
										href={`/run/${job.id}?workspace=${job.workspace_id}`}
										target="_blank"
										rel="noopener noreferrer"
										class="flex items-center gap-1 min-w-0"
									>
										<span class="truncate flex-shrink min-w-0">{truncateRev(job.id, 8)}</span>
										<ExternalLink size={12} class="flex-shrink-0" />
									</a>
								</span>
							</div>

							{#each fields as config (config.field)}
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
					{#if additionalFieldsCount > 0}
						<Button
							variant="subtle"
							unifiedSize="sm"
							onclick={() => (isExpanded = !isExpanded)}
							title="More details"
							wrapperClasses="-my-1.5"
						>
							More details
							<ChevronDown
								size={14}
								class={isExpanded ? 'transform rotate-180 transition-transform' : ''}
							/>
						</Button>
					{/if}
				</div>

				<!-- Expanded content for compact mode -->
				{#if isExpanded && additionalFieldsCount > 0}
					{@const expandedFields = relevantFields()
						.filter((f) => f.field !== 'run_id')
						.slice(1)}
					<!-- Show remaining fields in single column -->
					<div class="mt-2 pt-2 border-t" transition:slide={{ duration: 150 }}>
						<div class="flex flex-col gap-y-1">
							{#each expandedFields as config}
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
