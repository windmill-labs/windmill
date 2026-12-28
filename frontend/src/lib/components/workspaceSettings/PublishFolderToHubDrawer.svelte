<script lang="ts">
	import { Alert, Drawer, DrawerContent } from '$lib/components/common'
	import { Loader2 } from 'lucide-svelte'

	let drawer: Drawer | undefined = $state()
	let folder = $state('')

	export function open(name: string) {
		folder = name
		drawer?.openDrawer()
	}
</script>

<Drawer bind:this={drawer} size="1100px">
	<DrawerContent
		title="Publish {folder} to Hub"
		on:close={() => {
			drawer?.closeDrawer()
			folder = ''
		}}
	>
		{#if folder}
			{#key folder}
				<!-- Reaches Monaco and the flow graph, and Home preloads this drawer. -->
				{#await import('./DeployToHub.svelte')}
					<Loader2 class="animate-spin" />
				{:then Module}
					<Module.default {folder} />
				{:catch}
					<Alert type="error" title="Could not load this form">Reload the page to try again.</Alert>
				{/await}
			{/key}
		{/if}
	</DrawerContent>
</Drawer>
