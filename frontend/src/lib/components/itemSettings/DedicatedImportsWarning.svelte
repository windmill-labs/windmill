<script lang="ts">
	import Alert from '$lib/components/common/alert/Alert.svelte'

	let { kind }: { kind: 'flow' | 'script' } = $props()
</script>

<Alert type="warning" title="Uses other workspace scripts" size="xs">
	{kind === 'flow'
		? 'Its steps use workspace scripts, which run in its dedicated processes.'
		: 'It imports workspace scripts, which run in its dedicated process.'}
	Code outside of main runs there with workspace admin rights, so keep these scripts where only workspace
	admins can edit them.
</Alert>
