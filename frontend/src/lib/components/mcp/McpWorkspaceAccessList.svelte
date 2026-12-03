<script lang="ts">
	import type { McpWorkspaceAccess } from '$lib/gen'
	import type { McpAccess } from './McpAccessPicker.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import { Badge } from '$lib/components/common'
	import { accessHint, accessLabel, restriction } from './workspaceAccess'

	interface Props {
		/** The workspaces the connection serves. */
		workspaces: McpWorkspaceAccess[]
		access: McpAccess
		/** Names the workspaces on the single line, for when it sits under a level being picked. */
		named?: boolean
	}

	let { workspaces, access, named = false }: Props = $props()

	const describe = (w: McpWorkspaceAccess) =>
		[accessLabel(w, access), restriction(w, access), accessHint(w, access)].join('\n')
	// Every workspace getting the same reads as one line; differing ones as one row each.
	const same = $derived(
		workspaces.length > 0 && workspaces.every((w) => describe(w) === describe(workspaces[0]))
	)
</script>

{#snippet access_(workspace: McpWorkspaceAccess, badgeFirst: boolean)}
	{@const restricted = restriction(workspace, access)}
	{#if restricted && badgeFirst}
		<Badge color="gray" small>Restricted</Badge>
	{/if}
	{accessLabel(workspace, access)}
	{#if restricted && !badgeFirst}
		<Badge color="gray" small>Restricted</Badge>
	{/if}
	<Tooltip small>{restricted ?? accessHint(workspace, access)}</Tooltip>
{/snippet}

{#if same}
	<div class="flex flex-wrap items-center gap-x-1.5 text-xs text-primary">
		{#if named}
			<span class="text-secondary">In {workspaces.map((w) => w.name).join(', ')}:</span>
		{/if}
		{@render access_(workspaces[0], false)}
	</div>
{:else if workspaces.length > 1}
	<ul class="flex flex-col divide-y rounded-md border max-h-60 overflow-y-auto">
		{#each workspaces as workspace (workspace.id)}
			<li class="flex items-center justify-between gap-2 px-2 py-1.5">
				<span class="text-xs text-emphasis truncate">{workspace.name}</span>
				<span class="flex shrink-0 items-center gap-1.5 text-xs text-secondary">
					{@render access_(workspace, true)}
				</span>
			</li>
		{/each}
	</ul>
{/if}
