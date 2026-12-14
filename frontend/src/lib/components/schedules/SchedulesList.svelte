<script lang="ts">
	import { MediaQuery } from 'svelte/reactivity'
	import { getLocalDraftHint } from '$lib/localDraftHints.svelte'
	import {
		ScheduleService,
		type ScheduleWJobs,
		type WorkspaceDeployUISettings,
		WorkspaceService
	} from '$lib/gen'
	import { canWrite, displayDate, getLocalSetting, pluralize, storeLocalSetting } from '$lib/utils'
	import { useEditRights, useScheduleLock } from '$lib/operatorWriteRights'
	import { withForkConflictRetry } from '$lib/utils/forkConflict'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import { Badge, Button, EmptyState, Skeleton } from '$lib/components/common'
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import NoDirectDeployAlert from '$lib/components/NoDirectDeployAlert.svelte'
	import Popover from '$lib/components/Popover.svelte'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import ScheduleUpcomingEvents from '$lib/components/schedules/ScheduleUpcomingEvents.svelte'
	import SharedBadge from '$lib/components/SharedBadge.svelte'
	import DraftBadge from '$lib/components/DraftBadge.svelte'
	import InheritedLabels from '$lib/components/InheritedLabels.svelte'
	import LabelBadge from '$lib/components/common/badge/LabelBadge.svelte'
	import { labelBadgeColor } from '$lib/components/labels/labelColors'
	import { labelCache, labelColorOf, labelWithGroup } from '$lib/components/labels/labelStore'
	import ShareModal from '$lib/components/ShareModal.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import { enterpriseLicense } from '$lib/stores'
	import {
		Calendar,
		Circle,
		Copy,
		Eye,
		FileUp,
		List,
		Loader2,
		Pen,
		Play,
		Plus,
		SearchX,
		Tag,
		Trash,
		TriangleAlert,
		UserPlus
	} from 'lucide-svelte'
	import { isNewTabClick } from '$lib/navigation'
	import { sendUserToast } from '$lib/toast'
	import FilterSearchbar, {
		hasActiveFilters,
		useUrlSyncedFilterInstance
	} from '$lib/components/FilterSearchbar.svelte'
	import { buildSchedulesFilterSchema } from '$lib/components/schedules/schedulesFilter'
	import NoItemFound from '$lib/components/home/NoItemFound.svelte'
	import TreeViewRoot from '$lib/components/home/TreeViewRoot.svelte'
	import TreeViewControls from '$lib/components/home/TreeViewControls.svelte'
	import { TreeViewState } from '$lib/components/home/treeViewState.svelte'
	import type { ItemType } from '$lib/components/home/treeViewUtils'
	import { twMerge } from 'tailwind-merge'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import JobPreview from '$lib/components/jobs/JobPreview.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import { onDestroy, untrack } from 'svelte'
	import { page } from '$app/stores'
	import { useHostedPage } from '$lib/components/hostedPage'
	import DeployWorkspaceDrawer from '$lib/components/DeployWorkspaceDrawer.svelte'
	import { ALL_DEPLOYABLE, isDeployable } from '$lib/utils_deployable'
	import { runScheduleNow } from '$lib/components/triggers/scheduled/utils'
	import ScheduleEditor from '$lib/components/triggers/schedules/ScheduleEditor.svelte'
	import {
		useOperatingWorkspace,
		useOperatingUser
	} from '$lib/components/operatingWorkspace.svelte'
	const scheduleLock = useScheduleLock()
	const editRights = useEditRights()

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const hosted = useHostedPage()

	function editSchedule(path: string, isFlow: boolean) {
		if (hosted) hosted.openItem(path)
		else scheduleEditor?.openEdit(path, isFlow)
	}

	const MISSED_VISIBLE_MS = 7 * 24 * 60 * 60 * 1000

	let schedules: ScheduleWJobs[] = $state([])
	let shareModal: ShareModal | undefined = $state()
	let loading = $state(true)
	let canDirectDeploy = $state(false)
	let loadingSchedulesWithJobStats = $state(true)
	let deploymentDrawer: DeployWorkspaceDrawer | undefined = $state()
	let deployUiSettings: WorkspaceDeployUISettings | undefined = $state(undefined)

	async function getDeployUiSettings() {
		if (!$enterpriseLicense) {
			deployUiSettings = ALL_DEPLOYABLE
			return
		}
		let settings = await WorkspaceService.getPublicSettings({ workspace: $operatingWorkspace! })
		deployUiSettings = settings.deploy_ui ?? ALL_DEPLOYABLE
	}
	getDeployUiSettings()
	// Bumped by every load and on destroy: a load that resumes from an await under an older
	// value was superseded or outlived the page, and must not fetch or write anything more.
	let loadGeneration = 0
	onDestroy(() => {
		loadGeneration++
	})

	async function loadSchedules(): Promise<void> {
		const generation = ++loadGeneration
		const currentFilters = filters.val

		// Build API parameters from filters.
		// `includeDraftOnly` surfaces per-user drafts at paths that have
		// no deployed schedule — appended server-side when no narrowing
		// filter is set, so the user sees AI-agent-created drafts on
		// the home page.
		const apiParams: any = {
			workspace: $operatingWorkspace!,
			includeDraftOnly: true
		}

		if (currentFilters.schedule_path) {
			apiParams.schedulePath = currentFilters.schedule_path
		}
		if (currentFilters.path_start) {
			apiParams.pathStart = currentFilters.path_start
		}
		if (currentFilters.path) {
			apiParams.path = currentFilters.path
		}
		if (currentFilters.description) {
			apiParams.description = currentFilters.description
		}
		if (currentFilters.summary) {
			apiParams.summary = currentFilters.summary
		}
		if (currentFilters.args) {
			apiParams.args = currentFilters.args
		}
		if (currentFilters._default_) {
			apiParams.broadFilter = currentFilters._default_
		}
		if (currentFilters.label) {
			apiParams.label = currentFilters.label
		}

		const result: ScheduleWJobs[] = await ScheduleService.listSchedules(apiParams)
		if (generation !== loadGeneration) return

		// Extract unique values for autocomplete
		allPaths = Array.from(new Set(result.map((x) => x.path))).sort()
		allScriptPaths = Array.from(new Set(result.map((x) => x.script_path))).sort()
		allLabels = Array.from(
			new Set(result.flatMap((x) => [...(x.labels ?? []), ...(x.inherited_labels ?? [])]))
		).sort()

		schedules = result
		loading = false
		// after the schedule core data has been loaded, load all the job stats
		// TODO: we could potentially not reload the job stats on every call to loadSchedules, but for now it's
		// simpler to always call it. Update if performance becomes an issue.
		loadSchedulesWithJobStats(generation)
	}

	$effect(() => {
		filters.val
		if ($operatingWorkspace) {
			untrack(() => loadSchedules())
		}
	})

	async function loadSchedulesWithJobStats(generation: number): Promise<void> {
		loadingSchedulesWithJobStats = true
		let schedulesWithJobsByPath = new Map<string, ScheduleWJobs>()
		let schedulesWithJobsList = await ScheduleService.listSchedulesWithJobs({
			workspace: $operatingWorkspace!
		})
		if (generation !== loadGeneration) return
		schedulesWithJobsList.map((x) => {
			schedulesWithJobsByPath[x.path] = x
		})
		for (let schedule of schedules) {
			if (schedulesWithJobsByPath[schedule.path]) {
				schedule.jobs = schedulesWithJobsByPath[schedule.path].jobs
				schedule.late_run_streak = schedulesWithJobsByPath[schedule.path].late_run_streak
				schedule.missed_occurrences = schedulesWithJobsByPath[schedule.path].missed_occurrences
				schedule.last_missed_at = schedulesWithJobsByPath[schedule.path].last_missed_at
			}
		}
		loadingSchedulesWithJobStats = false
	}

	// Per-path counter bumped when a schedule toggle is cancelled or errors,
	// to force-remount that row's <Toggle>. Toggle uses `bind:checked` on
	// its native input; once the user clicks, the local checkbox state
	// diverges from the parent's prop expression, and Svelte 5 prop
	// reactivity won't push a same-valued prop back down. Re-mounting
	// re-initializes from the prop. List-page rows don't optimistically
	// flip `enabled`, so they need this nudge — but only the affected row,
	// not all rows on the page.
	let toggleResetVersions = $state<Record<string, number>>({})
	function bumpToggleReset(path: string) {
		toggleResetVersions[path] = (toggleResetVersions[path] ?? 0) + 1
	}

	async function setScheduleEnabled(path: string, enabled: boolean): Promise<void> {
		try {
			const ok = await withForkConflictRetry(
				(force) =>
					ScheduleService.setScheduleEnabled({
						path,
						workspace: $operatingWorkspace!,
						requestBody: { enabled, force }
					}),
				'schedule'
			)
			if (ok) {
				loadSchedules()
			} else {
				// Cancelled — nothing changed on the server, skip the reload
				// (which would re-fetch job stats and flash the loading flag)
				// and just nudge the toggle back to the prop value.
				bumpToggleReset(path)
			}
		} catch (err) {
			sendUserToast(`Cannot ` + (enabled ? 'enable' : 'disable') + ` schedule: ${err.body}`, true)
			bumpToggleReset(path)
			loadSchedules()
		}
	}

	let scheduleEditor: ScheduleEditor | undefined = $state()

	// Deep link: #<path> opens that schedule's edit drawer. Tracks the last
	// handled hash (not a one-shot flag) so a hash change on the already-mounted
	// page (e.g. the AI session preview re-pointing its tab) opens the drawer
	// too. Row links pre-set handledHash: their onclick already opens the drawer.
	let handledHash = ''
	$effect(() => {
		// A host opens rows itself, and the document's hash is not this page's.
		if (hosted) return
		const hash = $page.url.hash
		if (hash.length <= 1) {
			// Navigating away from a drawer target must clear the tracker, or
			// re-targeting the same schedule later would be skipped as already handled.
			handledHash = ''
			return
		}
		if (hash === handledHash || schedules.length === 0 || !scheduleEditor) return
		const path = hash.slice(1)
		const schedule = schedules.find((s) => s.path === path)
		if (schedule) {
			handledHash = hash
			scheduleEditor.openEdit(path, schedule.is_flow)
		}
	})

	// Collect unique values for filter autocomplete
	let allPaths: string[] = $state([])
	let allScriptPaths: string[] = $state([])
	let allLabels: string[] = $state([])

	// FilterSearchbar setup
	let userFoldersFilterType = $derived(
		operatingUser.current?.is_super_admin && operatingUser.current.username.includes('@')
			? 'only f/*'
			: operatingUser.current?.is_admin || operatingUser.current?.is_super_admin
				? 'u/username and f/*'
				: undefined
	)
	let schedulesFilterSchema = $derived(
		buildSchedulesFilterSchema({
			paths: allPaths,
			scriptPaths: allScriptPaths,
			labels: allLabels,
			showUserFoldersFilter: userFoldersFilterType !== undefined,
			userFoldersLabel:
				userFoldersFilterType === 'only f/*'
					? 'Only f/*'
					: `Only u/${operatingUser.current?.username} and f/*`
		})
	)
	let filters = useUrlSyncedFilterInstance(untrack(() => schedulesFilterSchema))
	// A link can carry the user folders filter to someone it is not offered to, where it would sit
	// set with no chip to clear it. Dropped only once a user is actually known: `resolved` also
	// holds for a lookup that came back with nobody.
	$effect(() => {
		if (!operatingUser.resolved($operatingWorkspace) || !operatingUser.current) return
		if (userFoldersFilterType !== undefined) return
		if (!filters.val.user_folders_only) return
		untrack(() => {
			const { user_folders_only: _, ...rest } = filters.val
			filters.val = rest
		})
	})

	let activeFilters = $derived(hasActiveFilters(filters.val))
	let allFolders = $derived(
		Array.from(
			new Set(
				(schedules ?? [])
					.map((x) => x.path.split('/').slice(0, 2).join('/'))
					.filter((x) => x.startsWith('f/'))
			)
		)
			.sort()
			.map((f) => f.replace(/^f\//, ''))
	)
	let presets = $derived([
		...allFolders.map((f) => ({ name: `f/${f}`, value: `path_start:\\ f/${f}/` })),
		...allLabels.map((l) => ({ name: l, value: `label:\\ ${l}` })),
		...(!schedulesFilterSchema.user_folders_only.hidden
			? [
					{
						name: schedulesFilterSchema.user_folders_only.label ?? '?',
						value: 'user_folders_only:\\ true'
					}
				]
			: [])
	])

	let nbDisplayed = $state(15)

	const tree = new TreeViewState('schedulesTreeView')
	let filterEnabledDisabled: 'all' | 'enabled' | 'disabled' = $state('all')
	// A filter opens every folder so no match hides behind a closed one; Expand/Collapse all
	// has no effect then.
	let treeForceExpanded = $derived(activeFilters || filterEnabledDisabled !== 'all')

	const SCHEDULE_PATH_KIND_FILTER_SETTING = 'schedulePathKindFilter'
	let selectedFilterKind = $state(
		(getLocalSetting(SCHEDULE_PATH_KIND_FILTER_SETTING) as 'schedule' | 'script_flow') ?? 'schedule'
	)

	$effect(() => {
		storeLocalSetting(SCHEDULE_PATH_KIND_FILTER_SETTING, selectedFilterKind)
	})

	function filterItemsPathsBaseOnUserFilters(
		item: ScheduleWJobs,
		selectedFilterKind: 'schedule' | 'script_flow',
		userFoldersOnly: boolean
	) {
		if (userFoldersOnly) {
			if (selectedFilterKind === 'schedule') {
				return (
					!item.path.startsWith('u/') ||
					item.path.startsWith('u/' + operatingUser.current?.username + '/')
				)
			} else {
				return (
					!item.script_path.startsWith('u/') ||
					item.script_path.startsWith('u/' + operatingUser.current?.username + '/')
				)
			}
		} else {
			return true
		}
	}

	function filterItemsBasedOnEnabledDisabled(
		item: ScheduleWJobs,
		filterEnabledDisabled: 'all' | 'enabled' | 'disabled'
	) {
		// Draft-only rows have nothing deployed, so they read as disabled here
		// too — matching the off, disabled toggle the row renders.
		const enabled = !item.draft_only && item.enabled
		if (filterEnabledDisabled === 'all') return true
		if (filterEnabledDisabled === 'enabled') return enabled
		if (filterEnabledDisabled === 'disabled') return !enabled
	}

	// Filter schedules client-side for enabled/disabled and user folders
	let filteredItems = $derived.by(() => {
		return schedules?.filter(
			(x) =>
				filterItemsPathsBaseOnUserFilters(
					x,
					selectedFilterKind,
					userFoldersFilterType !== undefined && !!filters.val.user_folders_only
				) && filterItemsBasedOnEnabledDisabled(x, filterEnabledDisabled)
		)
	})

	let items = $derived(filteredItems)
	// The row's buttons show from md up; their menu entries are there for narrower screens.
	const wide = new MediaQuery('min-width: 768px')
</script>

{#snippet scheduleRow(s: ScheduleWJobs, inTree: boolean, depth: number)}
	{@const {
		path,
		error,
		summary,
		edited_by,
		edited_at,
		schedule,
		timezone,
		enabled,
		script_path,
		is_flow,
		extra_perms,
		jobs,
		late_run_streak,
		missed_occurrences,
		last_missed_at,
		paused_until,
		labels,
		inherited_labels,
		draft_only,
		is_draft
	} = s}
	{@const hasDraft = getLocalDraftHint($operatingWorkspace, 'trigger_schedule', path) ?? is_draft}
	{@const canEdit = editRights.canEditItem('schedule', path, extra_perms)}
	{@const href = `${is_flow ? '/flows/get' : '/scripts/get'}/${script_path}`}
	{@const avg_s = jobs ? jobs.reduce((acc, x) => acc + x.duration_ms, 0) / jobs.length : undefined}

	<div
		class={twMerge(
			'bg-surface-tertiary hover:bg-surface-hover w-full items-center px-4 py-2 gap-4 flex flex-col',
			inTree
				? 'border-b'
				: 'first-of-type:!border-t-0 first-of-type:rounded-t-md last-of-type:rounded-b-md'
		)}
		style={depth > 0 ? `padding-left: ${(depth + 1) * 16}px;` : ''}
	>
		<div class="w-full flex flex-wrap xl:flex-nowrap gap-x-3 md:gap-x-4 gap-y-2 items-center">
			<RowIcon kind={is_flow ? 'flow' : 'script'} />

			<a
				href="#{path}"
				onclick={(e) => {
					if (!hosted && isNewTabClick(e)) return
					handledHash = `#${path}`
					editSchedule(path, is_flow)
				}}
				class="min-w-0 md:min-w-[8rem] basis-0 xl:basis-auto grow hover:underline decoration-gray-400"
			>
				<div class="text-emphasis flex-wrap text-left text-xs font-semibold mb-1 truncate">
					{summary || script_path}{hasDraft ? '*' : ''}
				</div>
				<div class="text-secondary text-xs truncate text-left">
					schedule: {path}
				</div>
			</a>
			<!-- Below xl this group wraps onto its own line under the name, so the name keeps its width. -->
			<div
				class="order-last basis-full pl-7 md:pl-8 xl:order-none xl:basis-auto xl:pl-0 flex flex-wrap gap-2 items-center min-w-0"
			>
				{#if labels?.length}
					{#each labels as label (label)}
						<LabelBadge
							color={labelBadgeColor(
								labelColorOf($labelCache, $operatingWorkspace, label),
								'subtle'
							)}
							icon={Tag}
							title="Label: {labelWithGroup($labelCache, $operatingWorkspace, label)}"
							selected={(filters.val.label ?? '').split(',').includes(label)}
							onclick={() => {
								const arr = (filters.val.label ?? '').split(',').filter(Boolean)
								const idx = arr.indexOf(label)
								if (idx >= 0) arr.splice(idx, 1)
								else arr.push(label)
								const newFilters = { ...filters.val }
								if (arr.length) newFilters.label = arr.join(',')
								else delete newFilters.label
								filters.val = newFilters
							}}>{label}</LabelBadge
						>
					{/each}
				{/if}
				<InheritedLabels labels={inherited_labels} workspace={$operatingWorkspace} color="subtle" />

				{#if paused_until && new Date(paused_until) > new Date()}
					<Badge color="yellow">Paused until {new Date(paused_until).toLocaleString()}</Badge>
				{/if}

				<div class="gap-2 items-center flex shrink-0">
					<Tooltip placement="bottom">
						<Badge color="blue" class="font-mono">{schedule}</Badge>
						{#snippet text()}
							<ScheduleUpcomingEvents
								workspace={$operatingWorkspace!}
								{path}
								{schedule}
								{timezone}
								draftOnly={draft_only}
							/>
						{/snippet}
					</Tooltip>
					<Badge color="gray">{timezone}</Badge>
				</div>

				<div class="flex flex-row gap-1 items-center">
					<SharedBadge
						canWrite={canWrite(path, extra_perms!, operatingUser.current)}
						extraPerms={extra_perms}
					/>
				</div>
			</div>

			<!-- Below md an empty status column is dropped, so a draft-only row's badge and toggle
			     still fit beside the name. -->
			<div class="w-4 md:w-10 shrink-0 max-md:[&:not(:has(*))]:hidden">
				{#if error}
					<Popover notClickable>
						<span class="flex h-4 w-4">
							<Circle
								class="text-red-600 animate-ping absolute inline-flex fill-current"
								size={12}
							/>
							<Circle class="text-red-600 relative inline-flex fill-current" size={12} />
						</span>
						{#snippet text()}
							<div>
								The schedule disabled itself because there was an error scheduling the next job: {error}
							</div>
						{/snippet}
					</Popover>
				{:else if late_run_streak}
					<Popover notClickable>
						<TriangleAlert size={16} class="text-yellow-600" />
						{#snippet text()}
							<div>
								Missed {pluralize(missed_occurrences ?? 0, 'occurrence')}: the last
								{late_run_streak === 1 ? 'run' : `${late_run_streak} runs in a row`} started or finished
								too late.
							</div>
						{/snippet}
					</Popover>
				{:else if last_missed_at && Date.now() - new Date(last_missed_at).getTime() < MISSED_VISIBLE_MS}
					<Popover notClickable>
						<TriangleAlert size={16} class="text-secondary" />
						{#snippet text()}
							<div>
								Missed {pluralize(missed_occurrences ?? 0, 'occurrence')}, the last on
								{displayDate(last_missed_at)}. On schedule since.
							</div>
						{/snippet}
					</Popover>
				{/if}
			</div>

			<div class="flex items-center justify-end gap-2 shrink-0 xl:min-w-[8rem]">
				<DraftBadge {draft_only} is_draft={hasDraft} />
				{#key toggleResetVersions[path] ?? 0}
					<Toggle
						disabled={draft_only || !!$scheduleLock}
						options={{
							title: draft_only
								? 'Draft only: deploy the schedule to enable it'
								: ($scheduleLock ??
									(hasDraft
										? 'Enables/disables the deployed schedule; the draft is not affected'
										: undefined))
						}}
						checked={!draft_only && enabled}
						on:change={(e) => {
							if (canEdit) {
								setScheduleEnabled(path, e.detail)
							} else {
								sendUserToast('not enough permission', true)
								// Permission denied — bump the row's reset
								// counter so the Toggle remounts back to the
								// prop value. Without this, the local
								// `bind:checked` flip from the user's click
								// stays stuck on.
								bumpToggleReset(path)
							}
						}}
					/>
				{/key}
			</div>
			<div class="flex gap-2 items-center justify-end shrink-0">
				<Button
					href={`/runs/?schedule_path=${path}&job_trigger_kind=schedule&show_future_jobs=true`}
					disabled={draft_only}
					unifiedSize="md"
					startIcon={{ icon: List }}
					variant="subtle"
					wrapperClasses="max-md:hidden"
				>
					Runs
				</Button>
				<Button
					on:click={() => editSchedule(path, is_flow)}
					unifiedSize="md"
					startIcon={{ icon: canEdit ? Pen : Eye }}
					variant="subtle"
					wrapperClasses="max-md:hidden"
				>
					{canEdit ? 'Edit' : 'View'}
				</Button>
				<Dropdown
					size="md"
					items={[
						{
							displayName: `View ${is_flow ? 'Flow' : 'Script'}`,
							icon: Eye,
							...(hosted ? { action: () => hosted.openLink(href) } : { href })
						},
						{
							displayName: `Duplicate schedule`,
							icon: Copy,
							disabled: !!$scheduleLock || !canDirectDeploy,
							tooltip: $scheduleLock,
							action: () => {
								scheduleEditor?.openNew(is_flow, script_path, path)
							}
						},
						{
							displayName: 'Delete',
							type: 'delete',
							icon: Trash,
							disabled: !canEdit,
							tooltip: $scheduleLock,
							action: async () => {
								await ScheduleService.deleteSchedule({
									workspace: $operatingWorkspace ?? '',
									path
								})
								loadSchedules()
							}
						},
						{
							displayName: canEdit ? 'Edit' : 'View',
							icon: canEdit ? Pen : Eye,
							hide: wide.current,
							action: () => {
								editSchedule(path, is_flow)
							}
						},
						...(isDeployable('trigger', path, deployUiSettings)
							? [
									{
										displayName: 'Deploy to prod/staging',
										icon: FileUp,
										action: () => {
											deploymentDrawer?.openDrawer(path, 'trigger', {
												triggers: {
													kind: 'schedules'
												}
											})
										}
									}
								]
							: []),
						{
							displayName: 'View runs',
							icon: List,
							disabled: draft_only,
							hide: wide.current,
							href: `/runs/?schedule_path=${path}&job_trigger_kind=schedule&show_future_jobs=true`
						},
						{
							displayName: 'Audit logs',
							icon: Eye,
							href: `/audit_logs?resource=${path}`
						},
						{
							displayName: 'Run now',
							icon: Play,
							action: () => {
								runScheduleNow(script_path, path, is_flow, $operatingWorkspace!)
							}
						},
						{
							displayName: 'Share',
							icon: UserPlus,
							action: () => {
								shareModal?.openDrawer(path, 'schedule')
							}
						}
					]}
				/>
			</div>
		</div>
		<div class="w-full flex flex-wrap justify-between items-baseline gap-x-4 gap-y-1">
			{#if loadingSchedulesWithJobStats}
				<div class="flex gap-1 ml-0.5 text-xs text-secondary items-center">
					<Loader2 size={14} class="animate-spin" />
					<span>Job stats loading...</span>
				</div>
			{:else}
				<div class="flex gap-1.5 ml-0.5 items-baseline flex-row-reverse">
					{#if avg_s}
						<div class="pl-2 text-secondary text-xs">Avg: {(avg_s / 1000).toFixed(2)}s</div>
					{/if}
					{#each jobs ?? [] as job}
						{@const h = (avg_s ? job.duration_ms / avg_s : 1) * 7 + 3}
						<a href="/run/{job.id}?workspace={$operatingWorkspace}">
							<JobPreview id={job.id} class="p-4">
								<div>
									<div
										class="{job.success ? 'bg-green-300' : 'bg-red-300'} mx-auto w-1.5"
										style="height: {h}px"
									></div>
									<!-- <div class="text-[0.6em] mt-0.5 text-center text-primary"
									>{(job.duration_ms / 1000).toFixed(2)}s</div
								> -->
								</div>
							</JobPreview>
						</a>
					{/each}
				</div>
			{/if}
			<div
				class="ml-auto flex flex-wrap text-xs text-secondary gap-1 items-center justify-end min-w-0 pr-2"
				>{#if edited_by}<div class="truncate">edited by {edited_by}</div>{/if}<div class="truncate"
					>{edited_by ? 'at ' : ''}{displayDate(edited_at)}</div
				></div
			></div
		>
	</div>
{/snippet}

{#snippet treeLeaf(item: ItemType, depth: number)}
	{@render scheduleRow(item as unknown as ScheduleWJobs, true, depth)}
{/snippet}

<DeployWorkspaceDrawer bind:this={deploymentDrawer} />
<ScheduleEditor onUpdate={loadSchedules} bind:this={scheduleEditor} />

{#if $operatingWorkspace && !editRights.capabilities.visibility.schedules}
	<div class="bg-red-100 border-l-4 border-red-600 text-orange-700 p-4 m-4 mt-12" role="alert">
		<p class="font-bold">Unauthorized</p>
		<p>Page not available for your role</p>
	</div>
{:else}
	<CenteredPage>
		<PageHeader
			title="Schedules"
			tooltip="Trigger Scripts and Flows according to a cron schedule"
			documentationLink="https://www.windmill.dev/docs/core_concepts/scheduling"
		>
			{#if canDirectDeploy}
				<Button
					unifiedSize="md"
					variant="accent"
					startIcon={{ icon: Plus }}
					disabled={!!$scheduleLock}
					title={$scheduleLock}
					on:click={() => scheduleEditor?.openNew(false)}
					aiId="schedules-add-schedule"
					aiNavigation
					aiDescription="Add schedule"
				>
					New schedule
				</Button>
			{/if}
		</PageHeader>
		<NoDirectDeployAlert kind="schedule" onUpdateCanEditStatus={(v) => (canDirectDeploy = v)} />
		<div class="w-full h-full flex flex-col">
			<div class="flex flex-row flex-wrap items-center justify-end gap-x-4 gap-y-2 pb-4">
				<TreeViewControls {tree} forceExpanded={treeForceExpanded} class="mr-auto" />
				<ToggleButtonGroup bind:selected={filterEnabledDisabled} class="w-fit">
					{#snippet children({ item })}
						<ToggleButton value="all" label="All" {item} />
						<ToggleButton value="enabled" label="Enabled" {item} />
						<ToggleButton value="disabled" label="Disabled" {item} />
					{/snippet}
				</ToggleButtonGroup>
				<FilterSearchbar
					schema={schedulesFilterSchema}
					bind:value={filters.val}
					class="grow basis-full md:basis-auto md:max-w-[26rem]"
					{presets}
				/>
			</div>
			{#if loading}
				{#each new Array(6) as _}
					<Skeleton layout={[[6], 0.4]} />
				{/each}
			{:else if !schedules?.length}
				{#if activeFilters}
					<EmptyState
						icon={SearchX}
						title="No schedules found"
						description="No schedule matches the current filters. Try clearing or widening them."
					/>
				{:else}
					<EmptyState
						icon={Calendar}
						title="No schedules yet"
						description="Schedules run a script or flow automatically on a cron expression."
						action={{
							label: 'Add a schedule',
							icon: Plus,
							onClick: () => scheduleEditor?.openNew(false),
							disabled: !!$scheduleLock || !canDirectDeploy,
							title: $scheduleLock,
							aiId: 'schedules-empty-add',
							aiNavigation: true,
							aiDescription: 'Add schedule'
						}}
					/>
				{/if}
			{:else if items?.length}
				{#if tree.treeView}
					<TreeViewRoot
						items={items as unknown as ItemType[]}
						collapseAll={tree.collapseAll}
						isSearching={treeForceExpanded}
						showCode={() => {}}
						leaf={treeLeaf}
					/>
				{:else}
					<div class="border rounded-md divide-y">
						{#each items.slice(0, nbDisplayed) as s (s.path)}
							{@render scheduleRow(s, false, 0)}
						{/each}
					</div>
				{/if}
			{:else}
				<NoItemFound />
			{/if}
		</div>
		{#if !tree.treeView && items && items?.length > 15 && nbDisplayed < items.length}
			<div class="flex items-center gap-4 text-xs font-semibold text-emphasis">
				<span>{nbDisplayed} items out of {items.length}</span>
				<Button unifiedSize="sm" variant="subtle" on:click={() => (nbDisplayed += 30)}>
					Load 30 more
				</Button>
			</div>
		{/if}
	</CenteredPage>
{/if}

<ShareModal
	bind:this={shareModal}
	on:change={() => {
		loadSchedules()
	}}
/>
