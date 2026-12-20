<script lang="ts">
	import { ExternalLink } from 'lucide-svelte'
	import { yaml } from 'svelte-highlight/languages'
	import CopyableCodeBlock from '$lib/components/details/CopyableCodeBlock.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import { slackAppManifest } from './slackAppManifest'
	import { isCloudHosted } from '$lib/cloud'

	let socketMode = $state(false)
</script>

<div class="flex flex-col gap-2 text-xs text-primary">
	<span>
		Create a Slack app <a href="https://api.slack.com/apps?new_app=1" target="_blank"
			>in the Slack API console <ExternalLink size={12} class="inline-block" /></a
		>: pick "From a manifest", then YAML, and paste the manifest below. Then copy the Client ID,
		Client Secret and Signing Secret here. Token rotation must stay off. More in the
		<a href="https://www.windmill.dev/docs/misc/setup_oauth#slack" target="_blank"
			>Windmill docs <ExternalLink size={12} class="inline-block" /></a
		>.
	</span>
	{#if !isCloudHosted()}
		<Toggle
			bind:checked={socketMode}
			size="xs"
			options={{
				right: 'Slack cannot reach this instance (Socket Mode)',
				rightTooltip:
					'Windmill opens the connection to Slack instead of receiving requests from it. After creating the app, generate an app-level token with the connections:write scope under Basic Information, and set it here as the app-level token.'
			}}
		/>
	{/if}
	<div class="flex flex-col max-h-80 [&>div]:min-h-0">
		<CopyableCodeBlock
			code={slackAppManifest(window.location.origin, socketMode)}
			language={yaml}
		/>
	</div>
</div>
