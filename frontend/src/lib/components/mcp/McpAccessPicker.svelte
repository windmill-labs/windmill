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

	/** What each access level lets the client do. */
	export const ACCESS_HINTS: Record<McpAccess, string> = {
		full: 'Everything you can do yourself: explore, write, test and deploy drafts, and run.',
		read_run:
			'Explore, and run deployed scripts, flows and agents. The client changes nothing itself; what it runs can.',
		read: 'Explore and read. Nothing is run or changed.',
		selected:
			'The scripts and flows you pick, each as its own tool, and nothing else. To share a few automations.'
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
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import McpScopeSelector from './McpScopeSelector.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import McpToolList from './McpToolList.svelte'
	import { toolset } from './toolsets.svelte'
	import Section from '$lib/components/Section.svelte'
	import type { Snippet } from 'svelte'
	import { resource } from 'runed'
	import Alert from '$lib/components/common/alert/Alert.svelte'
	import { resolveSessionAccess } from '$lib/components/copilot/chat/global/sessionAccess'
	import { accessNarrowing } from './accessNarrowing'
	import { userWorkspaces } from '$lib/stores'

	interface Props {
		/** The workspace the selection picker browses. */
		workspaceId: string
		/** The workspaces the token reaches, to warn where one holds it to less than `access`. */
		workspaces?: string[]
		/** The token's MCP scopes, the workspace list aside. */
		scopes?: string[]
		access?: McpAccess
		initialScopes?: string[]
		/** Names the level that narrows nothing. */
		fullLabel?: string
		/** Rendered between the access choice and the tool list. */
		afterAccess?: Snippet
		/** A select, with the chosen level's meaning under it, for a narrow dialog. */
		asSelect?: boolean
	}

	let {
		workspaceId,
		workspaces = [],
		scopes = $bindable(),
		access = $bindable(),
		initialScopes = [],
		fullLabel = 'Build and run',
		afterAccess,
		asSelect = false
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

	let toolsCollapsed = $state(true)
	const toolsetAccess = $derived(access === 'selected' ? undefined : access)
	const tools = $derived(toolsetAccess && !toolsCollapsed ? toolset(toolsetAccess) : undefined)

	// Each workspace's access, as the chat resolves it, to compare with the level picked.
	const workspaceAccess = resource(
		// Rerun once the workspace list loads: until then a role reads as its legacy defaults.
		() => ({ ids: [...workspaces], roles: $userWorkspaces }),
		({ ids }) => Promise.all(ids.map(async (id) => ({ id, there: await resolveSessionAccess(id) })))
	)
	const narrowed = $derived(
		access
			? (workspaceAccess.current ?? []).flatMap(({ id, there }) => {
					const why = accessNarrowing(access!, there)
					return why ? [{ id, why }] : []
				})
			: []
	)
</script>

<div class="flex flex-col gap-4">
	<div>
		<span class="block mb-1 text-emphasis text-xs font-semibold">Access</span>
		{#if asSelect}
			<Select items={LEVELS} bind:value={() => access, (v) => v && (access = v as McpAccess)} />
			{#if access}
				<p class="mt-1 text-2xs text-secondary">{ACCESS_HINTS[access]}</p>
			{/if}
		{:else}
			<ToggleButtonGroup bind:selected={access} allowEmpty={false}>
				{#snippet children({ item })}
					<ToggleButton {item} value="full" label={fullLabel} tooltip={ACCESS_HINTS.full} />
					<ToggleButton
						{item}
						value="read_run"
						label="Read and run"
						tooltip={ACCESS_HINTS.read_run}
					/>
					<ToggleButton {item} value="read" label="Read only" tooltip={ACCESS_HINTS.read} />
					<ToggleButton
						{item}
						value="selected"
						label="Scripts and flows as tools"
						tooltip={ACCESS_HINTS.selected}
					/>
				{/snippet}
			</ToggleButtonGroup>
		{/if}
	</div>
	{#if narrowed.length > 0}
		<Alert type="warning" size="xs" title="Narrower in some workspaces">
			<ul class="flex flex-col gap-0.5">
				{#each narrowed as { id, why } (id)}
					<li>In <span class="font-semibold">{id}</span>, {why}.</li>
				{/each}
			</ul>
		</Alert>
	{/if}
	{@render afterAccess?.()}
	<!-- A dialog's caller lists the tools, and the select's caption says what a selection is. -->
	{#if toolsetAccess && !asSelect}
		<Section label="Tools the client gets" small collapsable bind:collapsed={toolsCollapsed}>
			<div class="-mt-2">
				<McpToolList {tools} />
			</div>
		</Section>
	{/if}
	{#if access === 'selected'}
		{#if !asSelect}
			<p class="text-2xs text-secondary -mt-2">
				The client can run these scripts and flows and nothing else: it cannot explore the
				workspace, read runs, build, or run anything outside the selection.
			</p>
		{/if}
		<!-- A selection names paths of one workspace, so switching workspace starts it over. -->
		{#key workspaceId}
			<McpScopeSelector {workspaceId} bind:scope={selection} initialScope={initialSelection} />
		{/key}
	{/if}
</div>
