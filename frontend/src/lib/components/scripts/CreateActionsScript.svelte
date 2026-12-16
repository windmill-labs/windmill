<script lang="ts">
	import { Code2, Plus } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
</script>

<div class="flex flex-row gap-2">
	<Button
		id="create-script-button"
		unifiedSize="lg"
		variant="accent"
		startIcon={{ icon: Plus }}
		href="/scripts/add"
		endIcon={{ icon: Code2 }}
	>
		Script
	</Button>
</div>
