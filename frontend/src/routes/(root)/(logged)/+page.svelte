<script lang="ts">
	import MarkupApprovalGate from '$lib/components/MarkupApprovalGate.svelte'
	import { AppService, FlowService, type OpenFlow, type Script } from '$lib/gen'
	import { roleCapabilities, userStore, workspaceStore } from '$lib/stores'
	import { HOME_COLUMN_WIDTH } from '$lib/consts'
	import { Alert, Button, Drawer, DrawerContent } from '$lib/components/common'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import FlowIcon from '$lib/components/home/FlowIcon.svelte'
	import { getScriptByPath } from '$lib/scripts'
	import type { HubItem } from '$lib/components/flows/pickers/model'
	import PickHubScript from '$lib/components/flows/pickers/PickHubScript.svelte'
	import PickHubFlow from '$lib/components/flows/pickers/PickHubFlow.svelte'
	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import { ExternalLink, GitFork, Globe2, Loader2, Code, LayoutDashboard } from 'lucide-svelte'
	import { hubBaseUrlStore } from '$lib/stores'

	import ItemsList from '$lib/components/home/ItemsList.svelte'
	import RecentRunsPanel from '$lib/components/home/RecentRunsPanel.svelte'
	import RecentRunsHeaderStatus from '$lib/components/home/RecentRunsHeaderStatus.svelte'
	import WaitingApprovalsHeaderStatus from '$lib/components/home/WaitingApprovalsHeaderStatus.svelte'
	import WaitingApprovalsPanel from '$lib/components/home/WaitingApprovalsPanel.svelte'
	import { useWaitingApprovals } from '$lib/components/home/waitingApprovals.svelte'
	import {
		allRunsHref,
		itemHref,
		totalLabel,
		usePanelOpen,
		useRecentRuns,
		type RecentRunItem
	} from '$lib/components/home/recentRuns.svelte'
	import {
		HOME_ACTION_FOLDS,
		homeActionsCompact,
		homeActionsGathered,
		homeActionsVersion,
		homeHeaderMenu
	} from '$lib/components/home/homeHeaderMenu.svelte'
	import { MediaQuery } from 'svelte/reactivity'
	import PickHubApp from '$lib/components/flows/pickers/PickHubApp.svelte'
	import { writable } from 'svelte/store'
	import type { EditorBreakpoint } from '$lib/components/apps/types'
	import { setQuery } from '$lib/navigation'
	import { useReducedMotion } from '$lib/svelte5Utils.svelte'
	import { page } from '$app/state'
	import { goto, replaceState } from '$app/navigation'
	import ForkWorkspaceBanner from '$lib/components/ForkWorkspaceBanner.svelte'
	import WorkspaceDraftsBanner from '$lib/components/WorkspaceDraftsBanner.svelte'
	import NoDirectDeployAlert from '$lib/components/NoDirectDeployAlert.svelte'
	import PageHeaderContent from '$lib/components/PageHeaderContent.svelte'
	import { useSearchParams } from '$lib/svelte5UtilsKit.svelte'
	import { z } from 'zod'
	import HomeAIChat from '$lib/components/home/HomeAIChat.svelte'
	import { onDestroy, onMount, untrack } from 'svelte'
	import { homeSnapshotShown, releaseHomeSnapshot, watchHomeForSnapshot } from '$lib/homeSnapshot'
	import OperatorTour from '$lib/components/tutorials/OperatorTour.svelte'
	import { consentToSeed, seedKey } from '$lib/components/apps/seedConsent'
	import {
		hasSeenOperatorTour,
		TOUR_PARAM,
		TOUR_PARAM_VALUE,
		TOUR_START_DELAY_MS
	} from '$lib/components/tutorials/operatorTour'

	type Tab = 'hub' | 'workspace'

	let tab = $state<Tab>('workspace')

	let subtab: 'flow' | 'script' | 'app' | 'agent' = $state('script')

	const searchParams = useSearchParams(z.object({ search: z.string().nullable() }))
	const getFilter = () => searchParams.search ?? ''
	const setFilter = (v: string) => (searchParams.search = v === '' ? null : v)

	let flowViewer: Drawer | undefined = $state(undefined)
	let flowViewerFlow: { flow?: OpenFlow & { id?: number } } | undefined = $state(undefined)

	let appViewer: Drawer | undefined = $state(undefined)
	let appViewerApp: { app?: any & { id?: number } } | undefined = $state(undefined)

	let codeViewer: Drawer | undefined = $state(undefined)
	let codeViewerContent: string = $state('')
	let codeViewerLanguage: Script['language'] = $state('deno')
	let codeViewerObj: HubItem | undefined = $state(undefined)

	const breakpoint = writable<EditorBreakpoint>('lg')

	async function viewCode(obj: HubItem) {
		codeViewerContent = ''
		codeViewerObj = undefined
		getScriptByPath(obj.path).then(({ content, language }) => {
			codeViewerContent = content
			codeViewerLanguage = language
			codeViewerObj = obj
		})

		codeViewer?.openDrawer?.()
	}

	async function viewFlow(obj: { flow_id: number }): Promise<void> {
		flowViewerFlow = undefined
		FlowService.getHubFlowById({ id: obj.flow_id }).then((hub) => {
			delete hub['comments']
			flowViewerFlow = hub
		})
		flowViewer?.openDrawer?.()
	}

	async function viewApp(obj: { app_id: number }): Promise<void> {
		appViewerApp = undefined
		AppService.getHubAppById({ id: obj.app_id }).then((hub) => {
			delete hub['comments']
			appViewerApp = hub
		})
		appViewer?.openDrawer?.()
	}

	let showCreateButtons = $state(false)

	let itemsList = $state<ItemsList>()
	let runsFolder = $derived(itemsList?.folderFilter())
	let showRuns = $derived(
		tab == 'workspace' && itemsList != undefined && !itemsList.isWorkspaceEmpty()
	)
	const recentRuns = useRecentRuns(() => ({
		workspace: $workspaceStore,
		folder: runsFolder,
		enabled: showRuns
	}))
	const runsPanelOpen = usePanelOpen()
	// The side panel needs the room of a desktop window; narrower, only the header status shows.
	const wide = new MediaQuery('min-width: 1024px')
	let showRunsPanel = $derived(showRuns && wide.current && runsPanelOpen.val)
	// Read whether or not the workspace shows the user any item: someone who can only approve,
	// through a group, may see none of its scripts or flows.
	const waitingApprovals = useWaitingApprovals(() => $workspaceStore ?? undefined)
	const approvalsSectionOpen = usePanelOpen('wm-home-approvals-open')
	let showApprovalsPanel = $derived(
		tab == 'workspace' && wide.current && approvalsSectionOpen.val && waitingApprovals.total > 0
	)
	let showApprovalsStatus = $derived(waitingApprovals.total > 0 && !showApprovalsPanel)
	let showSideColumn = $derived(showRunsPanel || showApprovalsPanel)
	const SIDE_CARD =
		'flex flex-col bg-surface-tertiary border border-border-light rounded-lg px-5 pt-2 pb-3 group-has-[[data-composer-open]]/home:bg-transparent group-has-[[data-composer-open]]/home:border-transparent'
	const runsMenuId = homeHeaderMenu.register(200, () => {
		const data = recentRuns.current
		if (!showRuns || showRunsPanel || !homeActionsGathered()) return []
		return [
			{
				displayName: data ? totalLabel(data) : 'Recent runs',
				description: data && data.failed_runs > 0 ? `${data.failed_runs} failed` : undefined,
				href: allRunsHref(runsFolder)
			}
		]
	})
	onDestroy(() => homeHeaderMenu.release(runsMenuId))
	// A run's item is shown in place in the list, among its folder's; one the list does not show
	// opens instead.
	async function revealRunItem(item: RecentRunItem) {
		if (!(await itemsList?.revealItem(item.path, item.kind))) await goto(itemHref(item))
	}

	// A workspace switch keeps this page mounted and swaps its contents under the reader, which
	// the mount animation below never covers. Replay it by hand instead of keying the page on the
	// workspace: a remount would drop the list's own state and refetch what it is already loading.
	let pageEl: HTMLDivElement | undefined = $state(undefined)
	// Height of the composer's column, which stays at the top while the composer is open.
	let pinnedHeight = $state(0)

	const reducedMotion = useReducedMotion()
	let animatedWorkspace = $workspaceStore
	$effect(() => {
		const ws = $workspaceStore
		if (ws === animatedWorkspace) return
		animatedWorkspace = ws
		untrack(() => {
			if (!pageEl || reducedMotion.val) return
			pageEl.animate([{ opacity: 0 }, { opacity: 1 }], { duration: 500, easing: 'ease-out' })
		})
	})

	// Replacing the snapshot `app.html` painted, the page is already on screen: no arrival to play.
	const fromSnapshot = homeSnapshotShown()
	onMount(() => {
		releaseHomeSnapshot()
		return watchHomeForSnapshot(() => ({
			workspace: $workspaceStore,
			userWorkspace: $userStore?.workspace_id
		}))
	})

	let operatorTour: OperatorTour | undefined = $state(undefined)

	// Delayed so the tabs the first steps point at exist. `runTutorial` refuses while a tour is
	// already running, which is the guard that matters — the tour ends by telling the operator
	// to start it again from the menu, so a start has to be possible for the life of the page.
	function startTour() {
		setTimeout(() => operatorTour?.runTutorial(), TOUR_START_DELAY_MS)
	}

	// The sidebar entry asks by URL parameter so it works from any page an operator can be on.
	// Read reactively rather than on mount: arriving from the menu while already on the home
	// page is a parameter change, not a new page.
	$effect(() => {
		if (page.url.searchParams.get(TOUR_PARAM) !== TOUR_PARAM_VALUE) return
		const user = $userStore
		if (!user) return
		untrack(() => {
			const url = new URL(page.url)
			url.searchParams.delete(TOUR_PARAM)
			replaceState(url, page.state)
			// Gated here too: the parameter is part of a URL anyone can type, and the tour
			// describes a home page that only operators see.
			if (!$roleCapabilities.code) startTour()
		})
	})

	onMount(async () => {
		// Operators get the tour once, and only when they have not been through it: they cannot
		// create anything, so the home page is the whole product to them and it is worth naming
		// its three tabs. Anyone who can build gets nothing — they have the create button.
		if ($roleCapabilities.code || page.url.searchParams.has(TOUR_PARAM)) return
		if (await hasSeenOperatorTour()) return
		startTour()
	})
</script>

<Drawer bind:this={codeViewer} size="900px">
	<DrawerContent title={codeViewerObj?.summary ?? ''} on:close={codeViewer.closeDrawer}>
		{#snippet actions()}
			<Button
				href="{$hubBaseUrlStore}/scripts/{codeViewerObj?.app ?? ''}/{codeViewerObj?.ask_id ?? 0}"
				variant="contained"
				color="light"
				size="xs"
				target="_blank"
				disabled={codeViewerObj == undefined}
			>
				<div class="flex gap-2 items-center">
					<Globe2 size={18} />
					View on the Hub
				</div>
			</Button>
			<Button
				href="/scripts/add?hub={encodeURIComponent(codeViewerObj?.path ?? '')}"
				startIcon={{ icon: GitFork }}
				variant="accent"
				size="xs"
				disabled={codeViewerObj == undefined}
			>
				Fork
			</Button>
		{/snippet}
		{#if codeViewerObj != undefined && codeViewerLanguage != undefined}
			<HighlightCode language={codeViewerLanguage} code={codeViewerContent} />
		{:else}
			<div class="p-2">
				<Loader2 class="animate-spin" />
			</div>
		{/if}
	</DrawerContent>
</Drawer>

<Drawer bind:this={flowViewer} size="1200px">
	<DrawerContent title="Hub flow" on:close={flowViewer.closeDrawer}>
		{#snippet actions()}
			<Button
				href="{$hubBaseUrlStore}/flows/{flowViewerFlow?.flow?.id}"
				variant="contained"
				color="light"
				size="xs"
				target="_blank"
				disabled={flowViewerFlow == undefined}
			>
				<div class="flex gap-2 items-center">
					<Globe2 size={18} />
					View on the Hub
				</div>
			</Button>

			<Button
				href="/flows/add?hub={flowViewerFlow?.flow?.id}"
				startIcon={{ icon: GitFork }}
				variant="accent"
				size="xs"
				disabled={flowViewerFlow == undefined}
			>
				Fork
			</Button>
		{/snippet}

		{#if flowViewerFlow?.flow}
			{#await import('$lib/components/FlowViewer.svelte')}
				<Loader2 class="animate-spin" />
			{:then Module}
				<Module.default flow={flowViewerFlow.flow} />
			{/await}
		{:else}
			<div class="p-2">
				<Loader2 class="animate-spin" />
			</div>
		{/if}
	</DrawerContent>
</Drawer>

<Drawer bind:this={appViewer} size="1200px">
	<DrawerContent title="Hub app" on:close={appViewer.closeDrawer}>
		{#snippet actions()}
			<Button
				href="{$hubBaseUrlStore}/apps/{appViewerApp?.app?.id}"
				variant="contained"
				color="light"
				size="xs"
				target="_blank"
				disabled={appViewerApp == undefined}
			>
				<div class="flex gap-2 items-center">
					<Globe2 size={18} />
					View on the Hub
				</div>
			</Button>

			<Button
				href="/apps/add?hub={appViewerApp?.app?.id}"
				onClick={() => consentToSeed(seedKey('hub', appViewerApp?.app?.id ?? ''))}
				startIcon={{ icon: GitFork }}
				variant="accent"
				disabled={appViewerApp == undefined}
				size="xs"
			>
				Fork
			</Button>
		{/snippet}

		{#if appViewerApp?.app}
			<div class="p-4">
				<!-- Keyed so each Hub app asks again: its expressions run in this page. -->
				{#key appViewerApp.app.id}
					<MarkupApprovalGate title="This Hub app has not run" approveLabel="Preview the app">
						{#snippet message()}
							<p>
								Previewing it runs code written by its Hub author in this page, with your session.
							</p>
						{/snippet}
						{#await import('$lib/components/apps/editor/AppPreview.svelte')}
							<Loader2 class="animate-spin" />
						{:then Module}
							<Module.default
								app={appViewerApp?.app?.value}
								appPath="''"
								{breakpoint}
								policy={{}}
								workspace="hub"
								isEditor={false}
								context={{
									username: $userStore?.username ?? 'anonymous',
									email: $userStore?.email ?? 'anonymous',
									groups: $userStore?.groups ?? []
								}}
								summary={appViewerApp?.app.summary ?? ''}
								noBackend
								replaceStateFn={(path) => replaceState(path, page.state)}
								gotoFn={(path, opt) => goto(path, opt)}
							/>
						{/await}
					</MarkupApprovalGate>
				{/key}
			</div>
		{/if}
	</DrawerContent>
</Drawer>

{#snippet editRuleBadge()}
	<NoDirectDeployAlert onUpdateCanEditStatus={(v) => (showCreateButtons = v)} />
{/snippet}

{#snippet runsStatus()}
	<!-- Stays in the bar when the other actions gather into ⋮, down to the hourglass and the count:
	     it is the one thing in the bar that waits on the user. -->
	{#if showApprovalsStatus}
		<WaitingApprovalsHeaderStatus
			compact={homeActionsCompact()}
			approvals={waitingApprovals}
			onShowSection={wide.current ? () => (approvalsSectionOpen.val = true) : undefined}
		/>
	{/if}
	{#if showRuns && !showRunsPanel && !homeActionsGathered()}
		<RecentRunsHeaderStatus
			compact={homeActionsCompact()}
			runs={recentRuns}
			folder={runsFolder}
			onFocusItem={revealRunItem}
			onShowPanel={wide.current ? () => (runsPanelOpen.val = true) : undefined}
		/>
	{/if}
{/snippet}

<!-- The layout has already painted the sidebar and the surface behind it, so only what is new to
     this route fades in. It plays on every arrival at Home, not just the one off a workspace
     hand-over: that is the arrival it is for, and a soft one costs nothing on the others. -->
<div
	bind:this={pageEl}
	class="{fromSnapshot
		? ''
		: 'wm-page-in'} group/home flex flex-col w-full h-full overflow-y-auto items-center"
	style="scrollbar-gutter: stable both-edges;"
	style:--home-pinned="{pinnedHeight}px"
>
	<!-- Where edits to this workspace are made is a fact about the workspace, so it sits in the
	     header with the workspace's own name rather than above the list. -->
	<PageHeaderContent actions={editRuleBadge} />
	<!-- After the home menu (order 100): the run statuses close the bar. -->
	<PageHeaderContent
		actions={runsStatus}
		actionsOrder={200}
		actionFolds={HOME_ACTION_FOLDS}
		actionsVersion={`${homeActionsVersion()}:${showApprovalsStatus}`}
	/>

	<ForkWorkspaceBanner />
	<WorkspaceDraftsBanner />
	<div class="flex w-full justify-center {showSideColumn ? 'max-w-[1520px]' : ''}">
		<div class="flex flex-col items-center flex-1 min-w-0">
			<!-- While the composer is open this column stays at the top and the lists scroll under it. Its
	     parent holds the lists too, because a sticky element holds only inside its parent; its
	     background covers what passes under it, and the items' search bar sticks below it
	     (`--home-pinned`, ItemsList) rather than behind it. -->
			<div
				bind:clientHeight={pinnedHeight}
				class="{HOME_COLUMN_WIDTH} px-4 sm:px-8 md:px-8 h-fit w-full pb-6 shrink-0 bg-surface group-has-[[data-composer-open]]/home:sticky group-has-[[data-composer-open]]/home:top-0 group-has-[[data-composer-open]]/home:z-20"
			>
				<!-- HomeAIChat carries both the AI composer and the AI-independent CLI/MCP connect row;
		     the composer itself is gated on the workspace inside the component, which owns its own
		     vertical spacing because the hero and the bare connect row want different amounts of it. -->
				<HomeAIChat />

				{#if $workspaceStore == 'admins'}
					<Alert title="Admins workspace">
						The Admins workspace is for admins only and contains scripts whose purpose is to manage
						your Windmill instance, such as keeping resource types up to date.
					</Alert>
					<div class="my-4"></div>
				{/if}

				{#if tab == 'hub'}
					<div class="flex flex-col gap-y-16">
						<div class="flex flex-col pb-8">
							{#snippet toggleKinds()}
								<ToggleButtonGroup
									bind:selected={subtab}
									onSelected={(v) => {
										setQuery('kind', v, window.location.hash)
									}}
									noWFull
								>
									{#snippet children({ item })}
										<ToggleButton value="script" label="Scripts" icon={Code} {item} />
										<ToggleButton
											value="flow"
											label="Flows"
											icon={FlowIcon}
											selectedColor="#14b8a6"
											{item}
										/>
										<ToggleButton
											value="app"
											label="Apps"
											icon={LayoutDashboard}
											selectedColor="#fb923c"
											{item}
										/>
									{/snippet}
								</ToggleButtonGroup>
								<Button
									startIcon={{ icon: ExternalLink }}
									target="_blank"
									href={$hubBaseUrlStore}
									variant="default"
								>
									Hub
								</Button>
							{/snippet}

							{#if subtab == 'script'}
								<PickHubScript
									syncQuery
									bind:filter={getFilter, setFilter}
									on:pick={(e) => viewCode(e.detail)}
								>
									{#snippet children()}
										{@render toggleKinds?.()}
									{/snippet}
								</PickHubScript>
							{:else if subtab == 'flow'}
								<PickHubFlow
									syncQuery
									bind:filter={getFilter, setFilter}
									on:pick={(e) => viewFlow(e.detail)}
								>
									{#snippet children()}
										{@render toggleKinds?.()}
									{/snippet}
								</PickHubFlow>
							{:else if subtab == 'app'}
								<PickHubApp
									syncQuery
									bind:filter={getFilter, setFilter}
									on:pick={(e) => viewApp(e.detail)}
								>
									{#snippet children()}
										{@render toggleKinds?.()}
									{/snippet}
								</PickHubApp>
							{/if}
						</div>
					</div>
				{/if}
			</div>

			{#if tab == 'workspace'}
				<ItemsList bind:this={itemsList} bind:subtab showEditButtons={showCreateButtons} />
			{/if}
		</div>
		{#if showSideColumn}
			<!-- Beside the composer and the items card, as the page's cards, and like them its cards
		     lose their frame while the composer is open. The page scrolls, so the column holds to
		     the top and each list scrolls inside its card. `data-works-with-composer`: a press in
		     it leaves the composer open, as one in the items card does. -->
			<div
				data-works-with-composer
				class="sticky top-3 self-start shrink-0 w-[380px] max-[1180px]:w-[300px] -ml-2 mr-4 mt-3 mb-6 max-h-[calc(100dvh-48px-1.5rem)] flex flex-col gap-3"
			>
				{#if showApprovalsPanel}
					<!-- At most half the column with Recently run below it: a long queue scrolls inside.
					     The column has no height of its own, so a percentage would cap nothing. -->
					<aside
						class="{SIDE_CARD} min-h-0 {showRunsPanel
							? 'max-h-[calc((100dvh-48px-1.5rem)/2)]'
							: ''}"
						aria-label="Awaiting your approval"
					>
						<WaitingApprovalsPanel
							approvals={waitingApprovals}
							onCollapse={() => (approvalsSectionOpen.val = false)}
						/>
					</aside>
				{/if}
				{#if showRunsPanel}
					<aside class="{SIDE_CARD} min-h-0 flex-1" aria-label="Recently run">
						<RecentRunsPanel
							runs={recentRuns}
							folder={runsFolder}
							onFocusItem={revealRunItem}
							onCollapse={() => (runsPanelOpen.val = false)}
						/>
					</aside>
				{/if}
			</div>
		{/if}
	</div>
</div>

{#if !$roleCapabilities.code}
	<OperatorTour bind:this={operatorTour} />
{/if}
