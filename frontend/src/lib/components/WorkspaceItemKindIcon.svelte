<!--
@component
The glyph the rest of the app gives a workspace item's kind (see RowIcon), at the caller's size.
-->
<script module lang="ts">
	import { Bot, Code2, LayoutDashboard } from 'lucide-svelte'
	import BarsStaggered from '$lib/components/icons/BarsStaggered.svelte'
	import type { WorkspaceItemKind } from '$lib/components/workspacePicker'

	const workspaceItemIcons = {
		script: { icon: Code2, classes: 'text-blue-500 dark:text-blue-300' },
		flow: { icon: BarsStaggered, classes: 'text-teal-500' },
		app: { icon: LayoutDashboard, classes: 'text-orange-500' },
		agent: { icon: Bot, classes: 'text-violet-500' }
	}
</script>

<script lang="ts">
	let { kind, size = 14 }: { kind: WorkspaceItemKind; size?: number } = $props()
	const { icon: Icon, classes } = $derived(workspaceItemIcons[kind])
</script>

<Icon {size} class="flex-shrink-0 {classes}" />
