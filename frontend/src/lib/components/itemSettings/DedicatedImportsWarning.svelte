<script lang="ts">
	import Alert from '$lib/components/common/alert/Alert.svelte'
	import { dedicatedImportsNotice } from '$lib/workspaceImports'

	let { kind }: { kind: 'flow' | 'script' } = $props()
</script>

<Alert type="warning" title="Uses other workspace scripts" size="xs">
	{dedicatedImportsNotice(kind)}
</Alert>
