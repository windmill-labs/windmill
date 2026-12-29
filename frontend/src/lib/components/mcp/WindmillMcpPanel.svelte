<script lang="ts">
	import { ExternalLink } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import CreateToken from '$lib/components/settings/CreateToken.svelte'
	import { accountSettingsHref } from '$lib/components/sidebar/settings'
	import McpUpgradeNotice from './McpUpgradeNotice.svelte'
</script>

<div class="flex flex-col gap-4">
	<div class="flex items-start justify-between gap-3">
		<div class="flex flex-col gap-1">
			<h3 class="text-sm font-semibold text-emphasis">Build and run from your AI client</h3>
			<p class="text-xs text-secondary max-w-xl">
				Connect Claude, ChatGPT or Cursor to Windmill: build scripts, flows and apps, run your
				automations and check their runs, from your chat.
			</p>
		</div>
		<Button
			variant="subtle"
			unifiedSize="sm"
			href="https://www.windmill.dev/docs/core_concepts/mcp"
			target="_blank"
			startIcon={{ icon: ExternalLink }}
			wrapperClasses="shrink-0"
		>
			MCP docs
		</Button>
	</div>

	<McpUpgradeNotice />
	<CreateToken mcpOnly lockWorkspace onTokenCreated={() => {}} />

	<div class="flex flex-col gap-1 text-xs text-secondary">
		<p>See and revoke your connections in <a href={accountSettingsHref('tokens')}>Tokens</a>.</p>
		<p>
			Windmill's own AI assistant is configured in
			<a href={accountSettingsHref('ai')}>AI settings</a>.
		</p>
	</div>
</div>
