<script lang="ts">
	import { Plus } from 'lucide-svelte'
	import { Button } from '$lib/components/common'

	let { onAdd }: { onAdd: () => void } = $props()
</script>

<!-- Sits after the rightmost branch label, where the new branch appears. -->
<Button
	variant="subtle"
	unifiedSize="sm"
	startIcon={{ icon: Plus }}
	iconOnly
	aria-label="Add branch"
	title="Add branch"
	data-add-branch
	btnClasses="nokey nodrag nopan"
	onkeydown={(event: KeyboardEvent) => {
		if (event.key === 'Enter' || event.key === ' ') event.stopPropagation()
	}}
	on:pointerdown={(event) => event.stopPropagation()}
	onClick={onAdd}
/>
