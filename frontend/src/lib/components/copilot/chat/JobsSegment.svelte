<script lang="ts">
	import { Button } from '$lib/components/common'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import Portal from '$lib/components/Portal.svelte'
	import SessionStatusPopover from '$lib/components/sessions/SessionStatusPopover.svelte'
	import { zIndexes } from '$lib/zIndexes'
	import JobStatusIcon from '$lib/components/runs/JobStatusIcon.svelte'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import type { BadgeColor } from '$lib/components/common/badge/model'
	import {
		Ban,
		Calendar,
		Check,
		ChevronUp,
		CirclePlay,
		Hourglass,
		ThumbsUp,
		TimerOff,
		X
	} from 'lucide-svelte'
	import { slide } from 'svelte/transition'
	import { untrack } from 'svelte'
	import { JobService, type Job } from '$lib/gen'
	import { msToReadableTime } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import { getAiChatManager } from './aiChatManagerContext'
	import { formatElapsed } from './liveElapsed'
	import {
		chatJobsAttention,
		deriveChatJobStatus,
		type ChatJob,
		type ChatJobStatus
	} from './shared'

	// The background jobs the chat started, with their live status (the runs page's
	// JobStatusIcon), approval, cancel and open-in-run. In the global side-panel chat it is a
	// slim bar that summarizes them and opens the list in a popover.
	let {
		inline = undefined
	}: {
		/** A section of the session panel rather than a bar with a popover: the list is on
		 * show while the panel is, and a job needing attention asks for the panel. */
		inline?: { open: boolean; requestOpen: () => void }
	} = $props()

	const aiChatManager = getAiChatManager()
	const jobs = $derived(aiChatManager.backgroundJobs)

	const runningCount = $derived(jobs.filter((j) => j.status === 'running').length)
	const approvalCount = $derived(jobs.filter((j) => j.status === 'suspended').length)
	const queuedCount = $derived(
		jobs.filter((j) => j.status === 'queued' || j.status === 'scheduled').length
	)
	// A finished job counts as reviewed once its row has shown its terminal status on screen,
	// so it is marked from the row: a folded panel section renders no rows, and a row
	// scrolled out of the list waits until it is scrolled into view. The flag lives on the
	// job (persisted with it), so review state survives a reload.
	function markSeenWhenShown(job: ChatJob) {
		return (row: HTMLElement) => {
			if (!listShown || !isTerminal(job.status) || job.reviewed) return
			const observer = new IntersectionObserver(
				(entries) => {
					if (!entries.some((e) => e.intersectionRatio >= 0.5)) return
					observer.disconnect()
					aiChatManager.markJobsReviewed([job.jobId])
				},
				{ threshold: 0.5 }
			)
			observer.observe(row)
			return () => observer.disconnect()
		}
	}
	// Only unreviewed jobs feed the terminal readout: an outcome the user already
	// saw must not resurface on the chip when a later job finishes.
	const unreviewed = $derived(jobs.filter((j) => !j.reviewed))
	const allReviewed = $derived(jobs.length > 0 && unreviewed.length === 0)

	const failureCount = $derived(unreviewed.filter((j) => j.status === 'failure').length)
	const successCount = $derived(unreviewed.filter((j) => j.status === 'success').length)
	const liveCount = $derived(jobs.filter((j) => !isTerminal(j.status)).length)
	const hasLive = $derived(liveCount > 0)

	function isTerminal(status: ChatJobStatus): boolean {
		return status === 'success' || status === 'failure' || status === 'canceled'
	}

	// bg color for a status dot, keyed off the same vocabulary as the runs page:
	// blue running, violet approval, orange queued/scheduled, green ok, red fail.
	function dotClass(status: ChatJobStatus): string {
		switch (status) {
			case 'running':
				return 'bg-blue-500'
			case 'suspended':
				return 'bg-violet-500'
			case 'queued':
			case 'scheduled':
				return 'bg-orange-500'
			case 'success':
				return 'bg-green-500'
			case 'failure':
				return 'bg-red-500'
			default:
				return 'bg-gray-400'
		}
	}

	// The single discriminating segment of a path ("u/admin/wait" → "wait"); the
	// full label stays in the popover row + the chip's title.
	function shortName(label: string): string {
		const parts = label.split('/')
		return parts[parts.length - 1] || label
	}

	// Aggregate chip readout, priority-ordered so the most action-worthy state
	// wins the dot: approval > running > queued > failed > succeeded. A live run
	// takes the dot even if an earlier job failed (an unreviewed failure
	// resurfaces once idle). Once every finished job has been reviewed in the
	// popover, the chip relaxes to a neutral executed-count.
	const segment = $derived.by(
		(): { dot: string; pulse: boolean; text: string; danger: boolean } => {
			if (allReviewed)
				return {
					dot: 'bg-gray-400',
					pulse: false,
					text: `${jobs.length} job${jobs.length === 1 ? '' : 's'} executed`,
					danger: false
				}
			switch (chatJobsAttention(jobs)) {
				case 'suspended':
					return {
						dot: dotClass('suspended'),
						pulse: true,
						text: `${approvalCount} approval`,
						danger: false
					}
				case 'running': {
					if (runningCount === 1 && liveCount === 1) {
						const job = jobs.find((j) => j.status === 'running')
						return {
							dot: dotClass('running'),
							pulse: true,
							text: job ? shortName(job.label) : '1 running',
							danger: false
						}
					}
					return {
						dot: dotClass('running'),
						pulse: true,
						text: `${runningCount} running`,
						danger: false
					}
				}
				case 'queued':
					return {
						dot: dotClass('queued'),
						pulse: false,
						text: `${queuedCount} queued`,
						danger: false
					}
				case 'failure':
					return {
						dot: dotClass('failure'),
						pulse: false,
						text: `${failureCount} failed`,
						danger: true
					}
				case 'success':
					return {
						dot: dotClass('success'),
						pulse: false,
						text: `${successCount} succeeded`,
						danger: false
					}
				// Only canceled jobs are left unreviewed, and a cancel is not a success.
				default:
					return {
						dot: dotClass('canceled'),
						pulse: false,
						text: `${unreviewed.length} canceled`,
						danger: false
					}
			}
		}
	)

	// Elapsed labels for live jobs, live only. Jobs started at different moments cannot share a
	// tick aligned to each one's second, so the clock samples at 4 Hz: the whole-second labels
	// then change at most 250ms late, never skipping or repeating a second as a 1s interval does.
	let now = $state(Date.now())
	$effect(() => {
		if (!hasLive) return
		const t = setInterval(() => (now = Date.now()), 250)
		return () => clearInterval(t)
	})

	// Screen-reader announcement when a background job finishes — once per job (on
	// its terminal transition), never per elapsed tick (the clock above updates
	// `now`, not `jobs`, so this effect doesn't fire for it). Seed the seen-set on
	// the first run so pre-existing terminal jobs aren't announced on mount.
	let announcement = $state('')
	const announcedTerminal = new Set<string>()
	let announceInitialized = false
	$effect(() => {
		const terminal = jobs.filter((j) => isTerminal(j.status))
		if (!announceInitialized) {
			for (const j of terminal) announcedTerminal.add(j.jobId)
			announceInitialized = true
			return
		}
		// Announce every job that became terminal this tick in one utterance —
		// setting `announcement` per job would drop all but the last when several
		// finish together.
		const newlyDone = terminal.filter((j) => !announcedTerminal.has(j.jobId))
		for (const j of newlyDone) announcedTerminal.add(j.jobId)
		if (newlyDone.length > 0) {
			const parts = newlyDone.map((j) => {
				const verb =
					j.status === 'success' ? 'succeeded' : j.status === 'failure' ? 'failed' : 'was canceled'
				return `${shortName(j.label)} ${verb}`
			})
			announcement = `Background job${newlyDone.length > 1 ? 's' : ''}: ${parts.join('; ')}.`
		}
	})
	const runningJob = $derived(
		runningCount === 1 && liveCount === 1 ? jobs.find((j) => j.status === 'running') : undefined
	)
	const chipElapsed = $derived(runningJob ? formatElapsed(now - runningJob.createdAt) : '')

	// A folded Jobs section counts its jobs by status, with the icons and colours of the rows'
	// own status badges (JobStatusIcon), live ones first.
	const STATUS_BADGES: {
		status: ChatJobStatus
		color: BadgeColor
		icon: typeof Hourglass
		title: (n: number) => string
	}[] = [
		{
			status: 'suspended',
			color: 'violet',
			icon: Hourglass,
			title: (n) => `${n} waiting for approval`
		},
		{ status: 'running', color: 'yellow', icon: CirclePlay, title: (n) => `${n} running` },
		{ status: 'queued', color: 'gray', icon: Hourglass, title: (n) => `${n} queued` },
		{ status: 'scheduled', color: 'blue', icon: Calendar, title: (n) => `${n} scheduled` },
		{ status: 'failure', color: 'red', icon: X, title: (n) => `${n} failed` },
		{ status: 'success', color: 'green', icon: Check, title: (n) => `${n} succeeded` },
		{ status: 'canceled', color: 'gray', icon: Ban, title: (n) => `${n} canceled` }
	]
	const statusCounts = $derived(
		jobs.reduce<Partial<Record<ChatJobStatus, number>>>((counts, j) => {
			counts[j.status] = (counts[j.status] ?? 0) + 1
			return counts
		}, {})
	)

	// Popover rows: live jobs pinned to the top, then newest first.
	const sortedJobs = $derived(
		[...jobs].sort((a, b) => {
			const al = isTerminal(a.status) ? 1 : 0
			const bl = isTerminal(b.status) ? 1 : 0
			if (al !== bl) return al - bl
			return b.createdAt - a.createdAt
		})
	)

	function elapsedLabel(job: ChatJob): string {
		if (job.status === 'scheduled') return ''
		if (isTerminal(job.status)) {
			return job.durationMs !== undefined ? msToReadableTime(job.durationMs, 2) : ''
		}
		return formatElapsed(now - job.createdAt)
	}

	// The tooltip keeps seconds: past the first minute the compact relative label reads
	// runs launched seconds apart as the same "3m".
	const launchedFormat = new Intl.DateTimeFormat(undefined, {
		month: 'short',
		day: 'numeric',
		hour: 'numeric',
		minute: '2-digit',
		second: '2-digit'
	})

	function runHref(job: ChatJob): string {
		return `/run/${job.jobId}?workspace=${job.workspace}`
	}

	function openRun(job: ChatJob, e: MouseEvent) {
		// In /sessions the run opens in the preview pane; the global side-panel chat
		// has no runtime, so the row's link opens it in a new browser tab.
		if (aiChatManager.openRunInPreview) {
			e.preventDefault()
			aiChatManager.openRunInPreview({
				jobId: job.jobId,
				workspace: job.workspace,
				label: job.label
			})
		}
	}

	// --- Popover open state + auto-open on approval ---
	let open = $state(false)
	const listShown = $derived(inline ? inline.open : open)

	// A job entering the approval state needs attention, so open the popover to
	// surface its Approve action. Rising-edge only (a newly suspended job), so the
	// user can still dismiss it while the approval stays pending.
	let prevApprovalCount = 0
	$effect(() => {
		const count = approvalCount
		if (count > prevApprovalCount) {
			if (inline) untrack(() => inline.requestOpen())
			else open = true
		}
		prevApprovalCount = count
	})

	// --- Approval modal (reuses the run page's FlowStatusWaitingForEvents) ---
	let approvalOpen = $state(false)
	let approvalLabel = $state('')
	let approvalJob = $state<Job | undefined>(undefined)
	// Loaded with the job, not with this segment: the approval form reaches the code editor, and
	// the sessions page renders this segment on load.
	let FlowStatusWaitingForEvents = $state.raw<
		typeof import('$lib/components/FlowStatusWaitingForEvents.svelte').default | undefined
	>(undefined)

	async function openApproval(job: ChatJob) {
		approvalLabel = job.label
		approvalJob = undefined
		approvalOpen = true
		try {
			// The stored snapshot is trimmed; the approval form needs the full job
			// (flow_status + raw_flow), so fetch it fresh.
			const [full, form] = await Promise.all([
				JobService.getJob({
					workspace: job.workspace,
					id: job.jobId,
					noLogs: true,
					noCode: true
				}),
				import('$lib/components/FlowStatusWaitingForEvents.svelte')
			])
			FlowStatusWaitingForEvents = form.default
			if (deriveChatJobStatus(full) === 'suspended') {
				approvalJob = full
			} else {
				approvalOpen = false
				sendUserToast('This job is no longer waiting for approval.')
			}
		} catch (e) {
			approvalOpen = false
			console.error('Failed to load approval details', e)
			sendUserToast('Failed to load approval details', true)
		}
	}

	// When the modal closes, drop the loaded job and force an immediate poll so the
	// segment reflects the approve/reject without waiting for the next poll tick.
	$effect(() => {
		if (!approvalOpen && approvalJob) {
			approvalJob = undefined
			aiChatManager.refreshBackgroundJobs()
		}
	})

	const ariaLabel = $derived(
		hasLive
			? `Jobs, ${segment.text}${chipElapsed ? `, ${chipElapsed}` : ''}`
			: `Jobs, ${jobs.length} finished${failureCount > 0 ? `, ${failureCount} failed` : ''}`
	)
</script>

{#if jobs.length > 0}
	<!-- Live region so a background-job completion is announced to screen readers
	     even when the chip's visual change alone wouldn't be. role="status" already
	     implies aria-live="polite". -->
	<div class="sr-only" role="status">{announcement}</div>
	{#snippet inlineSummary()}
		{#each STATUS_BADGES as s (s.status)}
			{@const n = statusCounts[s.status] ?? 0}
			{#if n > 0}
				<Badge small color={s.color} baseClass="tabular-nums !px-1.5" title={s.title(n)}>
					<s.icon size={12} />
					{n}
				</Badge>
			{/if}
		{/each}
	{/snippet}
	<SessionStatusPopover
		bind:open
		label="Jobs"
		{ariaLabel}
		title="Jobs this session"
		items={sortedJobs}
		itemKey={(job) => job.jobId}
		rowTitle={(job) => job.label}
		onPick={openRun}
		itemHref={runHref}
		placement="top-end"
		usePointerDownOutside
		closeOnOtherPopoverOpen={false}
		triggerClass="flex h-[34px] w-full items-center rounded-md border bg-surface-tertiary px-3 hover:bg-surface-hover"
		maxHeightClass="max-h-[50vh]"
		inline={inline ? { heading: 'Jobs', summary: inlineSummary } : undefined}
		actionsShown={(job) =>
			job.status === 'suspended' ? 'always' : isTerminal(job.status) ? 'never' : 'hover'}
	>
		{#snippet customTrigger()}
			<span class="flex min-w-0 items-center gap-2 text-xs">
				<span class="shrink-0 font-normal text-primary">Jobs</span>
				<span
					class={`size-[7px] shrink-0 rounded-full ${segment.dot} ${segment.pulse ? 'motion-safe:animate-pulse' : ''}`}
				></span>
				<span
					class={`min-w-0 truncate font-normal ${runningJob ? 'text-2xs' : 'text-xs'} ${segment.danger ? 'text-red-500' : 'text-primary'}`}
					title={runningJob?.label ?? undefined}
					dir={runningJob ? 'rtl' : undefined}
				>
					<!-- Running single: show the FULL path, truncated with a LEADING ellipsis
					     (dir=rtl clips the start) so the disambiguating tail stays visible;
					     <bdi> keeps the path itself rendering left-to-right. Counts render as-is. -->
					{#if runningJob}<bdi>{runningJob.label}</bdi>{:else}{segment.text}{/if}
				</span>
				{#if chipElapsed}
					<span
						transition:slide={{ axis: 'x', duration: 200 }}
						class="shrink-0 tabular-nums text-2xs text-tertiary"
					>
						{chipElapsed}
					</span>
				{/if}
				<ChevronUp
					size={14}
					class={`shrink-0 text-secondary transition-transform duration-150 ${open ? 'rotate-180' : ''}`}
				/>
			</span>
		{/snippet}

		{#snippet row(job)}
			{#if job.status === 'queued' || !job.job}
				<!-- Queued: match the job detail page's orange badge (JobStatusIcon's
				     default queued badge is gray). Also covers the pre-first-fetch state. -->
				<Badge color="orange" baseClass="!px-1.5" title="Queued"><Hourglass size={13} /></Badge>
			{:else}
				<JobStatusIcon job={job.job} />
			{/if}
			<span class="min-w-0 grow truncate text-primary" {@attach markSeenWhenShown(job)}
				>{job.label}</span
			>
			<!-- Live rows are pinned on top with a ticking elapsed time and their Cancel/Approve
			     buttons; a launch time there would leave the label no room in the popover. -->
			{#if isTerminal(job.status) && !inline}
				<span
					class="shrink-0 tabular-nums text-tertiary"
					title={`Launched ${launchedFormat.format(job.createdAt)}`}
				>
					<TimeAgo date={new Date(job.createdAt).toISOString()} compact /> ago
				</span>
			{/if}
		{/snippet}
		{#snippet status(job)}
			<span class="shrink-0 tabular-nums text-tertiary">{elapsedLabel(job)}</span>
		{/snippet}
		{#snippet actions(job)}
			{#if job.status === 'suspended'}
				<Button
					unifiedSize="xs"
					variant="accent"
					startIcon={{ icon: ThumbsUp }}
					on:click={() => openApproval(job)}>Approve</Button
				>
			{/if}
			{#if !isTerminal(job.status)}
				<!-- The panel's rows have no room for a second labelled button. -->
				<Button
					unifiedSize="xs"
					variant={inline ? 'subtle' : 'accent'}
					destructive
					iconOnly={!!inline}
					title={inline ? 'Cancel' : undefined}
					startIcon={{ icon: TimerOff }}
					on:click={() => aiChatManager.cancelJob(job.jobId)}>Cancel</Button
				>
			{/if}
		{/snippet}
	</SessionStatusPopover>

	<!-- Portal to <body> + a z-index above the editor: opened from deep in the
	     sessions chat column, the modal would otherwise be trapped below the
	     preview-pane flow editor (Monaco at zIndexes.monacoEditor). -->
	<Portal target="body">
		<Modal
			title={`Approval — ${approvalLabel}`}
			bind:open={approvalOpen}
			minZIndex={zIndexes.monacoEditorSuggestions + 1}
		>
			{#if approvalJob && FlowStatusWaitingForEvents}
				<FlowStatusWaitingForEvents
					job={approvalJob}
					workspaceId={approvalJob.workspace_id}
					isOwner={true}
					light
					onAction={(approved) => {
						// Approving resumes the flow (back to running); optimistically drop the
						// suspended status so the segment updates instantly. Closing the modal
						// triggers the on-close effect above, which re-polls to reconcile.
						if (approved && approvalJob) {
							aiChatManager.updateJob(approvalJob.id, { status: 'running' })
						}
						approvalOpen = false
					}}
				/>
			{:else}
				<div class="p-6 text-center text-xs text-tertiary">Loading approval…</div>
			{/if}
		</Modal>
	</Portal>
{/if}
