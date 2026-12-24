<script lang="ts">
	import type { Snippet } from 'svelte'
	import { base } from '$app/paths'
	import { Badge, Button, Skeleton } from '$lib/components/common'
	import { GitModelService, type GitModelItemHistory } from '$lib/gen'
	import { displayDate, displayDateOnly } from '$lib/utils'
	import { sendUserToast } from '$lib/toast'
	import { ChevronDown, ChevronRight, ExternalLink } from 'lucide-svelte'
	import VersionListItem from '$lib/components/VersionListItem.svelte'
	import { gitModelState, repositoryUrl } from './gitModel.svelte'

	type Row = GitModelItemHistory['rows'][number]

	interface Props {
		workspace: string | undefined
		kind: 'flow' | 'script' | 'app'
		path: string
		/** The version shown, as the history's `version` of a row. */
		selected?: string
		onselect: (version: string) => void
		/**
		 * The item's own version list, given the date the commits start at: only versions
		 * deployed before it are listed. Rendered alone, with no date, outside the Git model.
		 */
		older: Snippet<[string | undefined]>
	}

	let { workspace, kind, path, selected, onselect, older }: Props = $props()

	const model = $derived(gitModelState(workspace))
	const history = $derived(
		workspace && model?.enabled
			? GitModelService.getGitModelItemHistory({ workspace, kind, path })
			: undefined
	)
	// Pages past the first, kept for the item they were read for.
	const itemKey = $derived(`${workspace}:${kind}:${path}`)
	let morePages: { item: string; rows: Row[]; next?: string } | undefined = $state()
	const more = $derived(morePages?.item === itemKey ? morePages : undefined)
	let loadingMore = $state(false)
	let expanded: Record<string, boolean> = $state({})

	async function showOlder(before: string) {
		if (!workspace) return
		const item = itemKey
		loadingMore = true
		try {
			const page = await GitModelService.getGitModelItemHistory({ workspace, kind, path, before })
			morePages = {
				item,
				rows: [...(more?.rows ?? []), ...page.rows],
				next: page.next_before
			}
		} catch (e) {
			sendUserToast(`Could not read older history: ${e}`, true)
		} finally {
			loadingMore = false
		}
	}

	const DEPLOY_STATES: Record<string, { label: string; color: 'yellow' | 'red' | 'gray' }> = {
		merged: { label: 'Waiting to deploy', color: 'yellow' },
		deploying: { label: 'Deploying', color: 'yellow' },
		failed: { label: 'Deploy failed', color: 'red' },
		reverted: { label: 'Reverted', color: 'gray' }
	}

	function title(row: Row): string {
		if (row.kind === 'merge' && row.pr_number) {
			return `Merged review #${row.pr_number}: ${row.review_title ?? row.subject}`
		}
		return row.subject
	}

	function meta(row: Row): string {
		const who = row.person_name ?? row.author_name
		const parts =
			row.kind === 'merge' && row.pr_number
				? [`merged by ${who}`]
				: row.kind === 'version'
					? [who]
					: [who, row.sha.slice(0, 7)]
		parts.push(displayDate(row.committed_at))
		return parts.filter(Boolean).join(' · ')
	}

	/** Why a version deployed here has no commit. */
	function notInGit(
		row: Row,
		inFork: boolean
	): { label: string; color: 'yellow' | 'red' | 'gray' } {
		if (inFork && row.git_state === 'pending')
			return { label: 'Not saved to Git yet', color: 'yellow' }
		if (inFork && row.git_state === 'failed')
			return { label: 'Could not be saved to Git', color: 'red' }
		return { label: 'Not in Git', color: 'gray' }
	}

	function link(row: Row): string | undefined {
		if (row.kind === 'version') return undefined
		return repositoryUrl(
			model,
			row.kind === 'merge' && row.pr_number ? `pull/${row.pr_number}` : `commit/${row.sha}`
		)
	}
</script>

{#if !history}
	{@render older(undefined)}
{:else}
	{#await history}
		<Skeleton layout={[[40], [40], [40]]} />
	{:then h}
		{#if !h.enabled}
			{@render older(undefined)}
		{:else}
			{@const rows = [...h.rows, ...(more?.rows ?? [])]}
			{@const next = more ? more.next : h.next_before}
			<div class="flex flex-col gap-2" data-testid="git-item-history">
				{#each rows as row (row.key)}
					{@const deployState = row.deploy_state ? DEPLOY_STATES[row.deploy_state] : undefined}
					{@const mark = row.kind === 'version' ? notInGit(row, h.in_fork) : undefined}
					{@const url = link(row)}
					<div class="flex flex-col gap-1" data-testid="git-history-row" data-kind={row.kind}>
						<VersionListItem
							selected={!!row.version && row.version === selected}
							onclick={() => {
								if (row.version) onselect(row.version)
							}}
						>
							<div class="flex flex-col gap-0.5 truncate">
								<span class="text-xs truncate" title={row.message}>{title(row)}</span>
								<span class="text-2xs text-secondary truncate" title={meta(row)}>{meta(row)}</span>
								{#if row.approved_by.length}
									<span
										class="text-2xs text-secondary truncate"
										data-testid="git-history-approvers"
									>
										approved by {row.approved_by.join(', ')}
									</span>
								{/if}
								{#if row.change === 'deleted'}
									<span class="text-2xs text-secondary">Deleted here</span>
								{:else if !row.version}
									<span class="text-2xs text-secondary">No version of its own to show</span>
								{/if}
								{#if deployState}
									<span><Badge small color={deployState.color}>{deployState.label}</Badge></span>
								{/if}
								{#if mark}
									<span data-testid="git-history-not-in-git">
										{#if mark.color === 'red'}
											<a href="{base}/git_activity?failed_only=true">
												<Badge small color={mark.color}>{mark.label}</Badge>
											</a>
										{:else}
											<Badge small color={mark.color}>{mark.label}</Badge>
										{/if}
									</span>
								{/if}
								{#if row.kind === 'merge' && row.hidden_items > 0}
									<span class="text-2xs text-secondary">
										and {row.hidden_items}
										{row.hidden_items === 1 ? 'item' : 'items'} you cannot see
									</span>
								{/if}
							</div>
							{#snippet action()}
								{#if url}
									<a
										href={url}
										target="_blank"
										rel="noopener noreferrer"
										class="mr-2 shrink-0 text-secondary hover:text-primary"
										title={row.pr_number
											? 'Open the pull request on GitHub'
											: 'Open the commit on GitHub'}
										aria-label={row.pr_number
											? 'Open the pull request on GitHub'
											: 'Open the commit on GitHub'}
									>
										<ExternalLink size={14} />
									</a>
								{/if}
							{/snippet}
						</VersionListItem>
						{#if row.commits.length > 0}
							<button
								type="button"
								class="flex items-center gap-1 text-2xs text-secondary hover:text-primary pl-2 w-fit"
								aria-expanded={!!expanded[row.key]}
								onclick={() => (expanded[row.key] = !expanded[row.key])}
							>
								{#if expanded[row.key]}<ChevronDown size={12} />{:else}<ChevronRight
										size={12}
									/>{/if}
								{row.commits.length}
								{row.commits.length === 1 ? 'commit' : 'commits'}
							</button>
							{#if expanded[row.key]}
								<ul class="flex flex-col gap-1 pl-5 border-l ml-3">
									{#each row.commits as c (c.sha)}
										{@const commitUrl = repositoryUrl(model, `commit/${c.sha}`)}
										<li class="flex flex-col text-2xs min-w-0">
											<span class="text-primary truncate" title={c.subject}>{c.subject}</span>
											<span class="text-secondary truncate">
												{c.author_name} ·
												{#if commitUrl}
													<a
														href={commitUrl}
														target="_blank"
														rel="noopener noreferrer"
														class="font-mono hover:text-primary">{c.sha.slice(0, 7)}</a
													>
												{:else}
													<span class="font-mono">{c.sha.slice(0, 7)}</span>
												{/if}
											</span>
										</li>
									{/each}
								</ul>
							{/if}
						{/if}
					</div>
				{:else}
					<div class="text-xs text-secondary">No commits yet.</div>
				{/each}
				{#if next}
					<Button
						variant="subtle"
						unifiedSize="sm"
						loading={loadingMore}
						onClick={() => showOlder(next)}
					>
						Show older
					</Button>
				{:else if h.divider_at}
					<div class="flex items-center gap-2 text-2xs text-secondary pt-2">
						<span class="border-t grow"></span>
						<span class="shrink-0">
							{h.in_fork ? 'Made from live on' : 'Connected to Git on'}
							{displayDateOnly(h.divider_at)}
						</span>
						<span class="border-t grow"></span>
					</div>
				{/if}
				{#if !next}
					{@render older(h.divider_at)}
				{/if}
			</div>
		{/if}
	{:catch}
		{@render older(undefined)}
	{/await}
{/if}
