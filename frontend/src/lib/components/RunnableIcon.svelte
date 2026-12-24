<script lang="ts">
	import type { PathRunType } from './apps/inputType'
	import IconedResourceType from './IconedResourceType.svelte'
	import WorkspaceItemKindIcon from './WorkspaceItemKindIcon.svelte'

	interface Props {
		kind: PathRunType
		path?: string
		size?: number
		width?: number
		height?: number
	}

	let { kind, path, size = 16, width, height }: Props = $props()
</script>

{#if (kind === 'script' || kind === 'hubscript') && path?.startsWith('hub/')}
	<IconedResourceType
		width="{width ?? size}px"
		height="{height ?? size}px"
		name={path.split('/')[2]}
		silent
	/>
{:else}
	<WorkspaceItemKindIcon kind={kind === 'hubscript' ? 'script' : kind} {size} />
{/if}
