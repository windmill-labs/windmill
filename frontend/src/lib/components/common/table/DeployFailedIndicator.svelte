<script lang="ts">
	import ConnectionIndicator from '$lib/components/common/alert/ConnectionIndicator.svelte'
</script>

<span role="img" aria-label="Deployment failed">
	<ConnectionIndicator
		connectionInfo={{
			connected: false,
			message: 'The last deployment failed. Open the page to see the error.'
		}}
	/>
</span>
