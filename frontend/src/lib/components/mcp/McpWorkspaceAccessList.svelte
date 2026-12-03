<script lang="ts">
	import type { Snippet } from 'svelte'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import type { McpWorkspaceAccess } from '$lib/gen'
	import type { McpAccess } from './McpAccessPicker.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import { Badge } from '$lib/components/common'
	import {
		accessHint,
		accessLabel,
		connectsSeparately,
		restriction,
		workspaceMcpUrl
	} from './workspaceAccess'

	interface Props {
		workspaces: McpWorkspaceAccess[]
		/** The workspaces the connection covers; with `all`, every one. */
		covered: string[]
		all: boolean
		access: McpAccess
		/** Names the workspaces on the single line, for when it sits under a level being picked. */
		named?: boolean
		/** After the single line, such as a control to change it. */
		trailing?: Snippet
	}

	let { workspaces, covered, all, access, named = false, trailing }: Props = $props()

	const listed = $derived(workspaces.filter((w) => all || covered.includes(w.id)))
	const describe = (w: McpWorkspaceAccess) =>
		[
			accessLabel(w, access),
			restriction(w, access),
			accessHint(w, access),
			connectsSeparately(w, all, covered, access)
		].join('\n')
	// Every workspace getting the same reads as one line; differing ones as one row each.
	const same = $derived(
		listed.length > 0 && listed.every((w) => describe(w) === describe(listed[0]))
	)
</script>

{#snippet access_(workspace: McpWorkspaceAccess, badgeFirst: boolean)}
	{@const restricted = restriction(workspace, access)}
	{#if restricted && badgeFirst}
		<Badge color="gray" small>Restricted</Badge>
	{/if}
	{accessLabel(workspace, access)}{connectsSeparately(workspace, all, covered, access)
		? ', connect separately'
		: ''}
	{#if restricted && !badgeFirst}
		<Badge color="gray" small>Restricted</Badge>
	{/if}
	<Tooltip small>{restricted ?? accessHint(workspace, access)}</Tooltip>
{/snippet}

{#if same}
	<div class="flex flex-wrap items-center gap-x-1.5 text-xs text-primary">
		{#if named}
			<span class="text-secondary">In {listed.map((w) => w.name).join(', ')}:</span>
		{/if}
		{@render access_(listed[0], false)}
		{@render trailing?.()}
	</div>
	{#if listed.length === 1 && connectsSeparately(listed[0], all, covered, access)}
		<ClipboardPanel content={workspaceMcpUrl(listed[0].id)} size="sm" />
	{/if}
{:else if listed.length > 1}
	<ul class="flex flex-col divide-y rounded-md border max-h-60 overflow-y-auto">
		{#each listed as workspace (workspace.id)}
			<li class="flex flex-col gap-1 px-2 py-1.5">
				<div class="flex items-center justify-between gap-2">
					<span class="text-xs text-emphasis truncate">{workspace.name}</span>
					<span class="flex shrink-0 items-center gap-1.5 text-xs text-secondary">
						{@render access_(workspace, true)}
					</span>
				</div>
				{#if connectsSeparately(workspace, all, covered, access)}
					<ClipboardPanel content={workspaceMcpUrl(workspace.id)} size="sm" />
				{/if}
			</li>
		{/each}
	</ul>
{/if}
