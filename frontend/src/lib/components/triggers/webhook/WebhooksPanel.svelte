<script lang="ts">
	import { Alert } from '$lib/components/common'
	import Description from '$lib/components/Description.svelte'
	import HighlightTheme from '$lib/components/HighlightTheme.svelte'
	import WebhooksConfigSection from './WebhooksConfigSection.svelte'
	import { Section } from '$lib/components/common'

	interface Props {
		token: string
		args?: Record<string, any>
		scopes?: string[]
		isFlow?: boolean
		runnableVersion?: string | undefined
		path: string
		newItem?: boolean
		/** See WebhooksConfigSection. */
		agent?: boolean
		chat?: boolean
	}

	let {
		token,
		args = {},
		scopes = [],
		isFlow = false,
		runnableVersion = undefined,
		path,
		newItem = false,
		agent = false,
		chat = false
	}: Props = $props()
</script>

<HighlightTheme />

<!-- Whatever hosts a runnable's webhook already names it: the triggers panel, the drawer title. -->
<Section label={agent ? 'API' : undefined} headless={!agent} class="flex flex-col gap-4">
	<Description link="https://www.windmill.dev/docs/core_concepts/webhooks">
		{#if agent}
			Call the agent from your own code or app. Each request starts a run{chat
				? ', and a memory_id keeps the conversation going'
				: ''}. Secure it with a token that can only run this agent.
		{:else}
			Run this {isFlow ? 'flow' : 'script'} from any app with an HTTP request. Each request needs a token
			and starts a run.
		{/if}
	</Description>
	{#if newItem}
		<Alert type="warning" title="Attached to a deployed path">
			The webhooks are only valid for a given path and will only trigger the deployed version of the
			{isFlow ? 'flow' : 'script'}.
		</Alert>
	{/if}
	<WebhooksConfigSection
		{isFlow}
		{path}
		{runnableVersion}
		{token}
		runnableArgs={args}
		{scopes}
		{agent}
		{chat}
	/>
</Section>
