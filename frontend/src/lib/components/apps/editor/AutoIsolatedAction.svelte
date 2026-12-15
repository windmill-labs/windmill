<script lang="ts">
	import { Button } from '$lib/components/common'
	import { ShieldCheck } from 'lucide-svelte'

	// The way forward for an app the viewer opened isolated on its own: its code showed no use
	// of the page, but if something in it needs the viewer's access after all, this asks.
	let { deployedBy, onOpen }: { deployedBy: string; onOpen: () => void } = $props()
</script>

<div class="fixed bottom-3 right-3 z-50">
	<Button
		variant="default"
		unifiedSize="xs"
		startIcon={{ icon: ShieldCheck }}
		title="Deployed by {deployedBy}, so it opened isolated and can't act as you. If something in it doesn't work, open it with your Windmill access."
		btnClasses="shadow-md bg-surface"
		onclick={onOpen}
	>
		Open with your access
	</Button>
</div>
