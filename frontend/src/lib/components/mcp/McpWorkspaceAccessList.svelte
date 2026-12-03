<script lang="ts">
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import type { McpWorkspaceAccess } from '$lib/gen'
	import type { McpAccess } from './McpAccessPicker.svelte'
	import Popover from '$lib/components/Popover.svelte'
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
		title?: string
	}

	let { workspaces, covered, all, access, title }: Props = $props()

	const listed = $derived(workspaces.filter((w) => all || covered.includes(w.id)))
</script>

{#if listed.length > 0}
	<div class="flex flex-col gap-1">
		{#if title}
			<p class="text-xs font-semibold text-emphasis">{title}</p>
		{/if}
		<ul class="flex flex-col divide-y rounded-md border max-h-60 overflow-y-auto">
			{#each listed as workspace (workspace.id)}
				{@const separate = connectsSeparately(workspace, all, covered, access)}
				{@const restricted = restriction(workspace, access)}
				<li class="flex flex-col gap-1 px-2 py-1.5">
					<div class="flex items-center justify-between gap-2">
						<span class="text-xs text-emphasis truncate">{workspace.name}</span>
						<span class="flex shrink-0 items-center gap-1.5 text-xs text-secondary">
							{accessLabel(workspace, access)}{separate ? ', connect separately' : ''}
							{#if restricted}
								<Popover notClickable>
									{#snippet text()}
										<div class="text-xs max-w-xs">{restricted}</div>
									{/snippet}
									<Badge color="gray" small>Restricted</Badge>
								</Popover>
							{/if}
							<Tooltip small>{accessHint(workspace, access)}</Tooltip>
						</span>
					</div>
					{#if separate}
						<ClipboardPanel content={workspaceMcpUrl(workspace.id)} size="sm" />
					{/if}
				</li>
			{/each}
		</ul>
	</div>
{/if}
