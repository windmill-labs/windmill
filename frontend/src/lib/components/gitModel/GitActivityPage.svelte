<script lang="ts">
	import { resource } from 'runed'
	import { base } from '$app/paths'
	import { page as pageState } from '$app/state'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import { Badge, EmptyState, Skeleton } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import Head from '$lib/components/table/Head.svelte'
	import Cell from '$lib/components/table/Cell.svelte'
	import { GitModelService, type GitModelActivity } from '$lib/gen'
	import { displayDate } from '$lib/utils'
	import { GitBranch } from 'lucide-svelte'
	import { gitModelState, repositoryUrl } from './gitModel.svelte'

	type Event = GitModelActivity['events'][number]

	interface Props {
		/** Live, or a fork, whose own exchanges are then the only ones listed. */
		workspace: string
	}

	let { workspace }: Props = $props()

	const model = $derived(gitModelState(workspace))
	let failedOnly = $state(pageState.url.searchParams.get('failed_only') === 'true')
	let path = $state(pageState.url.searchParams.get('path') ?? '')
	let person = $state('')
	let page = $state(1)
	// The `before` cursor of each page seen: index 0 is the first page.
	let cursors: (string | undefined)[] = $state([undefined])

	const activity = resource(
		[() => workspace, () => failedOnly, () => path, () => person, () => cursors[page - 1]],
		([ws, failed, p, who, before]) =>
			GitModelService.listGitModelActivity({
				workspace: ws,
				failedOnly: failed || undefined,
				path: p.trim() || undefined,
				person: who.trim() || undefined,
				before
			}),
		{ debounce: 300 }
	)

	function nextPage() {
		const next = activity.current?.next_before
		if (!next) return
		cursors[page] = next
		page += 1
	}

	const WHAT: Record<string, string> = {
		fork_created: 'Made a fork',
		fork_deleted: 'Deleted a fork',
		commit_pending: 'Saving a commit',
		commit_saved: 'Saved a commit',
		commit_superseded: 'Commit replaced by a later deploy',
		push_failed: 'Could not save a commit',
		push_retried: 'Tried saving the commit again',
		pr_opened: 'Opened a pull request',
		comment_to_github: 'Comment copied to GitHub',
		comment_from_github: 'Comment copied from GitHub',
		decision_to_github: 'Review decision copied to GitHub',
		decision_from_github: 'Review decision copied from GitHub',
		status_set: 'Set the review check on GitHub',
		poll_failed: 'Could not read the pull request',
		merged: 'Merged',
		deployed: 'Deployed to live',
		deploy_failed: 'Deploy failed',
		deploy_retried: 'Retried the deploy',
		reverted: 'Reverted',
		live_commit: 'Commit on the main branch',
		live_push_failed: 'Could not save a live deploy to Git'
	}

	function links(e: Event): { label: string; href: string }[] {
		const out: { label: string; href: string }[] = []
		const add = (label: string, href: string | undefined) => href && out.push({ label, href })
		if (e.pr_number) add(`#${e.pr_number}`, repositoryUrl(model, `pull/${e.pr_number}`))
		if (e.sha) add(e.sha.slice(0, 7), repositoryUrl(model, `commit/${e.sha}`))
		if (e.branch && !e.pr_number) add(e.branch, repositoryUrl(model, `tree/${e.branch}`))
		if (e.job_id)
			add('Job', `${base}/run/${e.job_id}?workspace=${e.fork ?? activity.current?.live}`)
		return out
	}

	function filtersChanged() {
		page = 1
		cursors = [undefined]
	}
</script>

<CenteredPage>
	<PageHeader
		title="Git activity"
		tooltip="What Windmill exchanged with the Git repository: forks, commits, pull requests, comments, merges and deploys, newest first."
	/>
	{#if model && !model.enabled}
		<EmptyState
			icon={GitBranch}
			title="Not connected to Git"
			description="This workspace does not save its changes to a Git repository."
		/>
	{:else}
		<div class="flex flex-wrap items-center gap-4 pt-6 pb-4">
			<Toggle
				size="sm"
				bind:checked={failedOnly}
				on:change={filtersChanged}
				options={{ right: 'Failed only' }}
			/>
			<div class="w-64">
				<TextInput
					bind:value={path}
					inputProps={{ placeholder: 'Item path, e.g. f/finance/', oninput: filtersChanged }}
				/>
			</div>
			<div class="w-64">
				<TextInput
					bind:value={person}
					inputProps={{ placeholder: 'Person, by name or email', oninput: filtersChanged }}
				/>
			</div>
		</div>
		{#if activity.error}
			<div class="text-sm text-red-500">{activity.error.message}</div>
		{:else}
			<DataTable
				paginated
				currentPage={page}
				hasMore={activity.current?.has_more ?? false}
				on:next={nextPage}
				on:previous={() => (page = Math.max(1, page - 1))}
			>
				<Head>
					<tr>
						<Cell head first class="w-40">Date</Cell>
						<Cell head class="w-40">Who</Cell>
						<Cell head>What</Cell>
						<Cell head>Items</Cell>
						<Cell head class="w-56">Result</Cell>
						<Cell head last class="w-40">Link</Cell>
					</tr>
				</Head>
				<tbody class="divide-y">
					{#if activity.current === undefined}
						{#each new Array(4) as _, i (i)}
							<tr><td colspan="6"><Skeleton layout={[[2]]} /></td></tr>
						{/each}
					{:else if activity.current.events.length === 0}
						<tr>
							<td colspan="6" class="text-xs text-secondary p-4">Nothing matches.</td>
						</tr>
					{:else}
						{#each activity.current.events as e (e.key)}
							<tr data-testid="git-activity-row" data-kind={e.kind}>
								<Cell first class="text-xs whitespace-nowrap">{displayDate(e.at)}</Cell>
								<Cell class="text-xs">
									<span title={e.actor_email}>{e.actor_name ?? e.actor_email ?? 'Windmill'}</span>
								</Cell>
								<Cell class="text-xs">
									<div class="flex flex-col gap-0.5">
										<span class="text-primary">{WHAT[e.kind] ?? e.kind}</span>
										{#if e.detail}
											<span class="text-2xs text-secondary truncate max-w-md" title={e.detail}
												>{e.detail}</span
											>
										{/if}
										{#if e.fork && !model?.fork}
											<span class="text-2xs text-secondary">in {e.fork}</span>
										{/if}
									</div>
								</Cell>
								<Cell class="text-xs">
									<div class="flex flex-col gap-0.5">
										{#each e.items as item (item.kind + item.path)}
											<span class="font-mono text-2xs truncate max-w-xs" title={item.path}
												>{item.path}</span
											>
										{/each}
									</div>
								</Cell>
								<Cell class="text-xs">
									{#if e.ok}
										<Badge small color="green">Done</Badge>
									{:else}
										<div class="flex flex-col gap-0.5">
											<span><Badge small color="red">Failed</Badge></span>
											{#if e.error}
												<span class="text-2xs text-secondary whitespace-normal" title={e.error}
													>{e.error}</span
												>
											{/if}
										</div>
									{/if}
								</Cell>
								<Cell last class="text-xs">
									<div class="flex flex-col gap-0.5">
										{#each links(e) as l (l.href)}
											<a
												href={l.href}
												target={l.href.startsWith('http') ? '_blank' : undefined}
												rel="noopener noreferrer"
												class="font-mono text-2xs truncate max-w-[10rem]">{l.label}</a
											>
										{/each}
									</div>
								</Cell>
							</tr>
						{/each}
					{/if}
				</tbody>
			</DataTable>
		{/if}
	{/if}
</CenteredPage>
