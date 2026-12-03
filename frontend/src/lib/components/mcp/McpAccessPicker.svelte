<script lang="ts" module>
	export type McpAccess = 'read' | 'read_run' | 'full' | 'selected'

	/** Marks a selection, so the per-workspace URLs add no API endpoint tools to it. */
	export const RUNNABLES_AS_TOOLS = 'mcp:runnables_as_tools'

	/** Carried by every build-and-run `mcp:all` token Windmill makes, so the tools server's URLs
	 *  serve it the AI session's tools; a plain `mcp:all` is an older token and keeps the endpoint
	 *  tools. Grants nothing, so it is never shown. */
	export const MCP_SESSION = 'mcp:session'

	export const ACCESS_SCOPES: Record<Exclude<McpAccess, 'selected'>, string[]> = {
		read: ['mcp:all', 'mcp:read_only'],
		read_run: ['mcp:all', 'mcp:read_run'],
		full: ['mcp:all', MCP_SESSION]
	}

	/** The access a token's MCP scopes give: `mcp:all` and how it is narrowed, or else a
	 *  selection of scripts, flows and endpoints. */
	export function mcpAccessOf(scopes: string[]): McpAccess {
		scopes = scopes.filter((s) => s !== RUNNABLES_AS_TOOLS && s !== MCP_SESSION)
		if (!scopes.includes('mcp:all')) return scopes.length > 0 ? 'selected' : 'full'
		if (scopes.includes('mcp:read_only')) return 'read'
		if (scopes.includes('mcp:read_run')) return 'read_run'
		return 'full'
	}
</script>

<script lang="ts">
	import McpScopeSelector from './McpScopeSelector.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import McpToolsModal from './McpToolsModal.svelte'
	import { Button } from '$lib/components/common'
	import type { Snippet } from 'svelte'
	import { ACCESS_HINTS } from './workspaceAccess'

	interface Props {
		/** The workspace the selection picker browses. */
		workspaceId: string
		/** The token's MCP scopes, the workspace list aside. */
		scopes?: string[]
		access?: McpAccess
		initialScopes?: string[]
		/** Names the level that narrows nothing. */
		fullLabel?: string
		/** Rendered right under the access choice, as part of it. */
		belowAccess?: Snippet
		/** Rendered after the access choice. */
		afterAccess?: Snippet
		/** Offers the chosen level's tools in a dialog. */
		showTools?: boolean
	}

	let {
		workspaceId,
		scopes = $bindable(),
		access = $bindable(),
		initialScopes = [],
		fullLabel = 'Build and run',
		belowAccess,
		afterAccess,
		showTools = false
	}: Props = $props()

	const LEVELS = $derived([
		{ value: 'full', label: fullLabel },
		{ value: 'read_run', label: 'Read and run' },
		{ value: 'read', label: 'Read only' },
		{ value: 'selected', label: 'Scripts and flows as tools' }
	])

	const initialAccess = mcpAccessOf(initialScopes)
	access = initialAccess
	const initialSelection =
		initialAccess === 'selected'
			? initialScopes.filter((s) => s !== RUNNABLES_AS_TOOLS && s !== MCP_SESSION).join(' ')
			: undefined
	let selection = $state(initialSelection ?? 'mcp:favorites')

	$effect(() => {
		scopes =
			access === 'selected' || access === undefined
				? [
						...selection.split(' ').filter((s) => s.length > 0 && s !== RUNNABLES_AS_TOOLS),
						RUNNABLES_AS_TOOLS
					]
				: ACCESS_SCOPES[access]
	})

	let toolsOpen = $state(false)
	const toolsetAccess = $derived(access === 'selected' ? undefined : access)
</script>

<div class="flex flex-col gap-4">
	<div>
		<div class="mb-1 flex items-center gap-1.5">
			<span class="text-emphasis text-xs font-semibold">Access</span>
			{#if showTools && toolsetAccess}
				<Button variant="default" unifiedSize="xs" onClick={() => (toolsOpen = true)}>
					Show tools
				</Button>
			{/if}
		</div>
		<Select items={LEVELS} bind:value={() => access, (v) => v && (access = v as McpAccess)} />
		{#if access}
			<p class="mt-1 text-2xs text-secondary">{ACCESS_HINTS[access]}</p>
		{/if}
		{@render belowAccess?.()}
	</div>
	{@render afterAccess?.()}
	{#if access === 'selected'}
		<!-- A selection names paths of one workspace, so switching workspace starts it over. -->
		{#key workspaceId}
			<McpScopeSelector {workspaceId} bind:scope={selection} initialScope={initialSelection} />
		{/key}
	{/if}
</div>
{#if toolsetAccess}
	<McpToolsModal bind:open={toolsOpen} level={toolsetAccess} />
{/if}
