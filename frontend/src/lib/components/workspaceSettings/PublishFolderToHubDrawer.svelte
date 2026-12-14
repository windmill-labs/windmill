<script lang="ts">
	import { Drawer, DrawerContent } from '$lib/components/common'
	import DeployToHub from './DeployToHub.svelte'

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
				<DeployToHub {folder} />
			{/key}
		{/if}
	</DrawerContent>
</Drawer>
