<script lang="ts">
	import { Badge } from '$lib/components/common'
	import { GitFork } from 'lucide-svelte'
	import { userWorkspaces, workspaceStore } from '$lib/stores'
	import GitBranchLabel from './GitBranchLabel.svelte'
	import GitSaveState from './GitSaveState.svelte'
	import { gitModelState } from './gitModel.svelte'

	interface Props {
		/** Width in rem of the navigation rail the page column runs under. */
		leftInset?: number
	}

	let { leftInset = 0 }: Props = $props()

	const fork = $derived(gitModelState($workspaceStore ?? undefined)?.fork ?? undefined)
	const liveName = $derived(
		fork
			? ($userWorkspaces.find((w) => w.id === fork.parent_workspace_id)?.name ??
					fork.parent_workspace_id)
			: undefined
	)
</script>

{#if fork}
	<div
		class="shrink-0 border-b bg-surface-secondary"
		style:padding-left="{leftInset}rem"
		data-testid="git-model-fork-strip"
	>
		<div class="flex items-center gap-2 px-4 h-10 min-w-0 text-xs">
			<Badge color="blue" small icon={{ icon: GitFork, position: 'left' }}>Fork</Badge>
			<span class="font-semibold text-emphasis truncate" data-testid="git-model-fork-strip-name"
				>{fork.title}</span
			>
			<GitBranchLabel branch={fork.branch} class="min-w-0" />
			<span class="text-hint">·</span>
			<span class="text-secondary truncate" title="This fork is a copy of {liveName}"
				>Live is not changed until your review is merged</span
			>
			{#if $workspaceStore}
				<div class="ml-auto">
					<GitSaveState workspace={$workspaceStore} />
				</div>
			{/if}
		</div>
	</div>
{/if}
