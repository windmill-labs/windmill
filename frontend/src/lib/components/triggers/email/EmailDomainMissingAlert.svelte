<script lang="ts">
	import Alert from '$lib/components/common/alert/Alert.svelte'
</script>

<Alert title="Email triggers are disabled" size="xs" type="warning">
	Ask an instance superadmin to set up the instance for email triggering (<a
		target="_blank"
		href="https://www.windmill.dev/docs/triggers/email_triggers#self-hosted">docs</a
	>) and to set the email domain in the instance settings.
</Alert>
