<script lang="ts">
	import { Drawer, DrawerContent } from '$lib/components/common'
	import McpConnectWizard from '$lib/components/mcp/McpConnectWizard.svelte'
	import { accountSettingsHref } from '$lib/components/sidebar/settings'

	let { open = $bindable() }: { open?: boolean } = $props()
</script>

<Drawer bind:open size="800px">
	<DrawerContent
		title="Connect Windmill MCP"
		documentationLink="https://www.windmill.dev/docs/core_concepts/mcp"
		on:close={() => (open = false)}
	>
		<div class="flex flex-col gap-4 pb-8">
			<div class="text-xs text-secondary">
				Connect Claude, ChatGPT or Cursor to Windmill's global AI session over MCP: build scripts,
				flows and apps, run your automations and inspect runs from your chat.
			</div>
			<McpConnectWizard onClose={() => (open = false)} />
			<div class="flex flex-col gap-1 border-t pt-3 text-xs text-secondary">
				<div>
					Tokens you create here are listed, and can be revoked, in
					<a href={accountSettingsHref('tokens')} class="text-accent hover:underline">Tokens</a>.
				</div>
				<div>
					Windmill's own AI assistant is configured in
					<a href={accountSettingsHref('ai')} class="text-accent hover:underline">AI settings</a>.
				</div>
			</div>
		</div>
	</DrawerContent>
</Drawer>
