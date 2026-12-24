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
	import McpAccessSection from './McpAccessSection.svelte'
	import McpLevelCards from './McpLevelCards.svelte'
	import type { Snippet } from 'svelte'
	import McpAccessLine from './McpAccessLine.svelte'
	import { ACCESS_HINTS, RANK, connectionLevel, givesAnything } from './workspaceAccess'
	import type { McpWorkspaceAccess } from '$lib/gen'
	import type { ToolsetLevel } from './toolsets.svelte'

	interface Props {
		/** The workspace the selection picker browses. */
		workspaceId: string
		/** The token's MCP scopes, the workspace list aside. */
		scopes?: string[]
		access?: McpAccess
		initialScopes?: string[]
		/** Rendered right under the access choice, as part of it. */
		belowAccess?: Snippet
		/** Rendered after the access choice. */
		afterAccess?: Snippet
		/** Offers the chosen level's tools in a dialog. */
		showTools?: boolean
		/** The workspaces the connection serves, whose best level is the one listed. */
		served?: McpWorkspaceAccess[]
		/** The highest level offered; scripts and flows as tools stay offered under it. */
		max?: ToolsetLevel
		/** Leaves out scripts and flows as tools, which MCP servers cover. */
		levelsOnly?: boolean
	}

	let {
		workspaceId,
		scopes = $bindable(),
		access = $bindable(),
		initialScopes = [],
		belowAccess,
		afterAccess,
		showTools = false,
		max,
		levelsOnly = false,
		served
	}: Props = $props()

	const LEVELS = $derived(
		[
			{ value: 'full', label: 'Build and run' },
			{ value: 'read_run', label: 'Read and run' },
			{ value: 'read', label: 'Read only' },
			{ value: 'selected', label: 'Scripts and flows as tools' }
		].filter((l) =>
			l.value === 'selected' ? !levelsOnly : !max || RANK[l.value as ToolsetLevel] <= RANK[max]
		)
	)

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

	const toolsetAccess = $derived(
		access === 'selected' || !access
			? undefined
			: served
				? connectionLevel(served, access).level
				: access
	)

	// With `levelsOnly`, the cards stop at what the roles in the served workspaces give, as on the
	// sign-in page. A level that leaves nothing of what a role offers keeps them all, to pick another.
	const cards = $derived.by(() => {
		const levels = LEVELS as { value: ToolsetLevel; label: string }[]
		if (!served?.length || !access) return levels
		const top = connectionLevel(served, 'full').level
		if (top) return levels.filter((l) => RANK[l.value] <= RANK[top])
		const picked = access
		return served.some((w) => givesAnything(w, 'full')) &&
			!served.some((w) => givesAnything(w, picked))
			? levels
			: []
	})
</script>

<div class="flex flex-col gap-4">
	<McpAccessSection
		title={levelsOnly ? 'What it can do' : undefined}
		tools={showTools && toolsetAccess ? { level: toolsetAccess } : undefined}
	>
		{#if levelsOnly && cards.length > 1}
			<McpLevelCards
				levels={cards}
				selected={toolsetAccess ?? access}
				onSelect={(v) => (access = v)}
			/>
			{@render belowAccess?.()}
		{:else if levelsOnly && served && access}
			<McpAccessLine labelled workspaces={served} {access} />
		{:else}
			<Select items={LEVELS} bind:value={() => access, (v) => v && (access = v as McpAccess)} />
			{#if access}
				<p class="text-2xs text-secondary">{ACCESS_HINTS[access]}</p>
			{/if}
			{@render belowAccess?.()}
		{/if}
	</McpAccessSection>
	{@render afterAccess?.()}
	{#if access === 'selected'}
		<!-- A selection names paths of one workspace, so switching workspace starts it over. -->
		{#key workspaceId}
			<McpScopeSelector {workspaceId} bind:scope={selection} initialScope={initialSelection} />
		{/key}
	{/if}
</div>
