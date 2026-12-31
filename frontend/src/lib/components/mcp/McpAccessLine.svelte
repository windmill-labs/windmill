<script lang="ts">
	import type { McpWorkspaceAccess } from '$lib/gen'
	import type { McpAccess } from './McpAccessPicker.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import type { Snippet } from 'svelte'
	import { connectionLevel, narrows } from './workspaceAccess'

	interface Props {
		/** The workspaces the connection serves. */
		workspaces: McpWorkspaceAccess[]
		access: McpAccess
		/** Names the level, for where no select already shows it. */
		labelled?: boolean
		/** Rendered after the level, to change it. */
		edit?: Snippet
	}

	let { workspaces, access, labelled = false, edit }: Props = $props()

	const shown = $derived(connectionLevel(workspaces, access))
	// Under a select, a workspace giving less than the level picked is what the sentence is about.
	// The top level names the role already.
	const less = $derived(
		labelled
			? shown.less && shown.level !== 'full'
			: access !== 'full' && workspaces.some((w) => narrows(w, access))
	)
	const off = $derived(workspaces.length > 0 && workspaces.every((w) => w.access === 'off'))
</script>

{#if labelled && off}
	<p class="text-xs text-primary">
		Your role doesn't allow Windmill MCP in {workspaces.length === 1
			? workspaces[0].name
			: 'any of these workspaces'}.
	</p>
{:else if labelled}
	<div class="flex items-center gap-1.5 text-xs text-primary">
		{shown.label}
		{#if shown.hint}<Tooltip small>{shown.hint}</Tooltip>{/if}
		{@render edit?.()}
	</div>
{/if}
{#if less}
	<p class="text-2xs text-secondary">
		In each workspace, the client can do at most what your role allows there.
	</p>
{/if}
