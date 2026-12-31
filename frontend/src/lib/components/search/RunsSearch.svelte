<script lang="ts">
	import { IndexSearchService, type SearchJobsIndexResponse } from '$lib/gen'
	import { enterpriseLicense, workspaceStore } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { AlertTriangle, Loader2 } from 'lucide-svelte'
	import TimeAgo from '../TimeAgo.svelte'
	import Popover from '../Popover.svelte'
	import { Alert } from '../common'
	import QuickMenuItem from './QuickMenuItem.svelte'
	import { goto } from '$app/navigation'
	import { displayDateOnly } from '$lib/utils'

	let debounceTimeout: any = undefined
	const debouncePeriod: number = 1000

	let loadingCompletedRuns: boolean = $state(false)

	let loadingMoreJobs: boolean = $state(false)

	interface Props {
		mouseMoved: boolean
		selectedWorkspace: string | undefined
		selectedItem: any
		queryParseErrors: string[]
		open: boolean
		loadedRuns: any[]
		selectItem: (idx: number) => any
		searchTerm: string
		runSearchRemainingCount: number | undefined
		runSearchTotalCount: number | undefined
		indexMetadata: SearchJobsIndexResponse['index_metadata']
	}

	let {
		mouseMoved = $bindable(),
		selectedWorkspace = $bindable(),
		selectedItem = $bindable(),
		queryParseErrors = $bindable(),
		open = $bindable(),
		loadedRuns = $bindable(),
		selectItem,
		searchTerm,
		runSearchRemainingCount = $bindable(),
		runSearchTotalCount = $bindable(),
		indexMetadata = $bindable()
	}: Props = $props()

	export function handleRunSearch(s: string) {
		clearTimeout(debounceTimeout)
		loadingCompletedRuns = true
		debounceTimeout = setTimeout(async () => {
			clearTimeout(debounceTimeout)
			let searchResults: SearchJobsIndexResponse
			try {
				searchResults = await IndexSearchService.searchJobsIndex({
					searchQuery: s,
					workspace: $workspaceStore!
				})

				if (s !== searchTerm) {
					loadingCompletedRuns = false
					return
				}

				loadedRuns = searchResults.hits ?? []
				runSearchTotalCount = searchResults.hit_count
				runSearchRemainingCount = (searchResults.hit_count ?? 0) - loadedRuns?.length
				queryParseErrors = searchResults.query_parse_errors ?? []
				indexMetadata = searchResults.index_metadata
				if (runSearchRemainingCount > 0) {
					loadedRuns.push({ search_id: 'opt:load_more_jobs' })
				}
			} catch (e) {
				sendUserToast(e.body, true)
			}
			loadingCompletedRuns = false
			selectedItem = selectItem(0)
		}, debouncePeriod)
	}

	async function loadMoreJobs(s: string, paginationOffset: number) {
		loadingMoreJobs = true
		let searchResults: SearchJobsIndexResponse
		try {
			searchResults = await IndexSearchService.searchJobsIndex({
				searchQuery: s,
				paginationOffset,
				workspace: $workspaceStore!
			})
			if (s !== searchTerm) {
				loadingMoreJobs = false
				return
			}
			loadedRuns.pop()
			loadedRuns = loadedRuns.concat(searchResults.hits)
			runSearchTotalCount = searchResults.hit_count
			runSearchRemainingCount = (searchResults.hit_count ?? 0) - loadedRuns?.length
			queryParseErrors = searchResults.query_parse_errors ?? []
			indexMetadata = searchResults.index_metadata
			if (runSearchRemainingCount > 0) {
				loadedRuns.push({ search_id: 'opt:load_more_jobs' })
			}
		} catch (e) {
			sendUserToast(e.body, true)
		}
		loadingMoreJobs = false
		selectedItem = selectItem(paginationOffset)
	}
</script>

{#snippet indexStatus()}
	{#if indexMetadata?.indexed_until || indexMetadata?.lost_lock_ownership}
		<div class="flex flex-row gap-1 items-center text-2xs text-secondary">
			{#if indexMetadata?.indexed_until}
				<span>
					Most recently indexed job was created <TimeAgo
						agoOnlyIfRecent
						date={indexMetadata.indexed_until}
					/>
				</span>
			{/if}
			{#if indexMetadata?.lost_lock_ownership}
				<Popover notClickable placement="top">
					<AlertTriangle size={14} class="text-yellow-500" />
					{#snippet text()}
						The current indexer is no longer indexing new jobs. This is most likely because of an
						ongoing deployment and indexing will resume once it's complete.
					{/snippet}
				</Popover>
			{/if}
		</div>
	{/if}
{/snippet}

{#if loadingCompletedRuns}
	<div class="flex w-full justify-center items-center h-48">
		<Loader2 size={24} class="animate-spin text-secondary" />
	</div>
{:else if loadedRuns && loadedRuns.length > 0}
	<div class="flex flex-row max-h-[70vh]">
		<div class="w-4/12 flex flex-col min-h-0 p-2">
			<div class="px-2 pt-1 pb-2 text-2xs text-secondary">
				{runSearchTotalCount} jobs matched the query
			</div>
			<div class="overflow-y-auto flex flex-col gap-0.5">
				{#each loadedRuns ?? [] as r}
					{#if r.search_id === 'opt:load_more_jobs'}
						{#if loadingMoreJobs}
							<div class="flex justify-center py-2">
								<Loader2 size={16} class="animate-spin text-secondary" />
							</div>
						{:else}
							<QuickMenuItem
								onselect={() => {
									selectedItem = r
									selectedWorkspace = undefined
									const paginationOffset = runSearchTotalCount! - runSearchRemainingCount!
									loadMoreJobs(searchTerm, paginationOffset)
								}}
								id="opt:load_more_jobs"
								hovered={r === selectedItem}
								containerClass="px-2 py-1.5"
								bind:mouseMoved
							>
								{#snippet itemReplacement()}
									<div class="text-xs text-accent">
										Load {runSearchRemainingCount} more
									</div>
								{/snippet}
							</QuickMenuItem>
						{/if}
					{:else}
						<QuickMenuItem
							href={`/run/${r?.document.id[0]}`}
							onselect={(shift) => {
								selectedItem = r
								selectedWorkspace = r?.document.workspace_id[0]
								if (shift) {
									window.open(`/run/${encodeURIComponent(r?.document.id[0] ?? '')}`, '_blank')
								}
							}}
							onkeyboardSpecificSelect={(shift) => {
								if (!shift) {
									open = false
									goto(`/run/${r?.document.id[0]}`)
								} else {
									window.open(`/run/${encodeURIComponent(r?.document.id[0] ?? '')}`, '_blank')
								}
							}}
							id={r?.document.id[0]}
							hovered={r === selectedItem}
							containerClass="px-2 py-1.5"
							bind:mouseMoved
						>
							{#snippet itemReplacement()}
								<div class="flex flex-row items-center gap-2 min-w-0">
									<div
										class="shrink-0 rounded-full w-2 h-2 {r?.document.success[0]
											? 'bg-green-500'
											: 'bg-red-500'}"
									></div>
									<div class="flex flex-col gap-0.5 min-w-0">
										<div class="text-xs font-semibold text-emphasis truncate">
											{r?.document.script_path}
										</div>
										<div class="flex flex-row gap-2 text-2xs text-secondary whitespace-nowrap">
											<span>{displayDateOnly(new Date(r?.document.created_at[0]))}</span>
											<TimeAgo date={r?.document.created_at[0] ?? ''} />
										</div>
									</div>
								</div>
							{/snippet}
						</QuickMenuItem>
					{/if}
				{/each}
			</div>
		</div>
		<div class="w-8/12 flex flex-col min-h-0 border-l">
			<div class="flex-1 min-h-0 overflow-y-auto p-4">
				{#if selectedItem?.document === undefined}
					<div class="text-xs text-hint">Select a result to preview</div>
				{:else}
					<!-- Dynamic: the job preview reaches the flow graph and monaco, and this search is
					     part of the global search modal. -->
					{#await import('../runs/JobRunsPreview.svelte') then JobPreview}
						<JobPreview.default id={selectedItem?.document?.id[0]} workspace={selectedWorkspace} />
					{/await}
				{/if}
			</div>
			{#if indexMetadata?.indexed_until || indexMetadata?.lost_lock_ownership}
				<div class="px-4 py-2 border-t">
					{@render indexStatus()}
				</div>
			{/if}
		</div>
	</div>
{:else}
	<div class="flex flex-col gap-4 items-center px-8 py-12 text-center">
		<div class="flex flex-col gap-1 items-center">
			{#if searchTerm === ''}
				<div class="text-sm font-semibold text-emphasis">Enter your search terms</div>
				<div class="text-xs text-secondary">
					Start typing to do full-text search across completed runs
				</div>
			{:else}
				<div class="text-sm font-semibold text-emphasis">No runs found</div>
				<div class="text-xs text-secondary">There were no completed runs that match your query</div>
			{/if}
		</div>
		<div class="text-2xs text-hint max-w-md">
			New runs might take a while to become searchable (by default ~5min).
			{#if indexMetadata?.max_index_time_window_secs}
				Search only covers the last {Math.round(indexMetadata.max_index_time_window_secs / 86400)}
				day(s), configurable in instance settings under Indexer.
			{/if}
		</div>
		{#if !$enterpriseLicense}
			<Alert title="This is an EE feature" type="warning" class="text-left">
				Full-text search on jobs is only available on EE.
			</Alert>
		{/if}
		{@render indexStatus()}
	</div>
{/if}
