<script lang="ts">
	import { Drawer, DrawerContent } from '$lib/components/common'
	import WindmillMcpPanel from '$lib/components/mcp/WindmillMcpPanel.svelte'

	let { open = $bindable() }: { open?: boolean } = $props()
</script>

<Drawer bind:open size="800px">
	<DrawerContent title="Windmill MCP" on:close={() => (open = false)}>
		<div class="pb-8">
			<WindmillMcpPanel />
		</div>
	</DrawerContent>
</Drawer>
