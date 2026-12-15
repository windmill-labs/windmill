<script lang="ts" module>
	export type McpAccess = 'read' | 'read_run' | 'full' | 'selected'

	/** Marks a selection, so the per-workspace URLs add no API endpoint tools to it. */
	export const RUNNABLES_AS_TOOLS = 'mcp:runnables_as_tools'

	/** Carried by every build-and-run `mcp:all` token Windmill makes, so the tools server's URLs
	 *  serve it the AI session's tools; a plain `mcp:all` is an older token and keeps the endpoint
	 *  tools. Grants nothing, so it is never shown. */
	export const MCP_SESSION = 'mcp:session'

	export const MCP_FOLDERS_PREFIX = 'mcp:folders:'

	export function parseFolderScopes(scopes: string[]): string[] {
		const out: string[] = []
		for (const s of scopes) {
			if (s.startsWith(MCP_FOLDERS_PREFIX)) {
				out.push(
					...s
						.slice(MCP_FOLDERS_PREFIX.length)
						.split(',')
						.map((p) => p.trim())
						.filter(Boolean)
				)
			}
		}
		return out
	}

	export const ACCESS_SCOPES: Record<Exclude<McpAccess, 'selected'>, string[]> = {
		read: ['mcp:all', 'mcp:read_only'],
		read_run: ['mcp:all', 'mcp:read_run'],
		full: ['mcp:all', MCP_SESSION]
	}

	/** The access a token's MCP scopes give: `mcp:all` and how it is narrowed, or else a
	 *  selection of scripts, flows and endpoints. */
	export function mcpAccessOf(scopes: string[]): McpAccess {
		scopes = scopes.filter(
			(s) => s !== RUNNABLES_AS_TOOLS && s !== MCP_SESSION && !s.startsWith(MCP_FOLDERS_PREFIX)
		)
		if (!scopes.includes('mcp:all')) return scopes.length > 0 ? 'selected' : 'full'
		if (scopes.includes('mcp:read_only')) return 'read'
		if (scopes.includes('mcp:read_run')) return 'read_run'
		return 'full'
	}
</script>

<script lang="ts">
	import McpScopeSelector from './McpScopeSelector.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import { safeSelectItems } from '$lib/components/select/utils.svelte'
	import { FolderService } from '$lib/gen'
	import { base } from '$app/paths'
	import McpAccessSection from './McpAccessSection.svelte'
	import type { Snippet } from 'svelte'
	import { ACCESS_HINTS, RANK, connectionLevel } from './workspaceAccess'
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
		/** Hide "Scripts and flows as tools" (global session MCP only) and offer folder scopes. */
		sessionOnly?: boolean
		/** Show optional folder scope picker for session access. */
		allowFolderScopes?: boolean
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
		served,
		sessionOnly = false,
		allowFolderScopes = false
	}: Props = $props()

	const LEVELS = $derived(
		[
			{ value: 'full', label: 'Everything your role allows' },
			{ value: 'read_run', label: 'Read and run' },
			{ value: 'read', label: 'Read only' },
			...(sessionOnly ? [] : [{ value: 'selected', label: 'Scripts and flows as tools' }])
		].filter((l) => !max || l.value === 'selected' || RANK[l.value as ToolsetLevel] <= RANK[max])
	)

	const initialAccess = mcpAccessOf(initialScopes)
	access = sessionOnly && initialAccess === 'selected' ? 'full' : initialAccess
	const initialSelection =
		initialAccess === 'selected'
			? initialScopes.filter((s) => s !== RUNNABLES_AS_TOOLS && s !== MCP_SESSION).join(' ')
			: undefined
	let selection = $state(initialSelection ?? 'mcp:favorites')
	let selectedFolders = $state<string[]>(parseFolderScopes(initialScopes))
	let availableFolders = $state<string[]>([])

	$effect(() => {
		if (!allowFolderScopes || !workspaceId) {
			availableFolders = []
			return
		}
		FolderService.listFolderNames({ workspace: workspaceId })
			.then((names) => {
				availableFolders = names
					.filter((n) => n !== 'app_groups' && n !== 'app_custom' && n !== 'app_themes')
					.map((n) => `f/${n}`)
			})
			.catch(() => {
				availableFolders = []
			})
	})

	$effect(() => {
		if (access === 'selected' || access === undefined) {
			scopes = [
				...selection.split(' ').filter((s) => s.length > 0 && s !== RUNNABLES_AS_TOOLS),
				RUNNABLES_AS_TOOLS
			]
		} else {
			const baseScopes = [...ACCESS_SCOPES[access]]
			if (selectedFolders.length > 0) {
				baseScopes.push(`${MCP_FOLDERS_PREFIX}${selectedFolders.join(',')}`)
			}
			scopes = baseScopes
		}
	})

	const toolsetAccess = $derived(
		access === 'selected' || !access
			? undefined
			: served
				? connectionLevel(served, access).level
				: access
	)
</script>

<div class="flex flex-col gap-4">
	<McpAccessSection tools={showTools && toolsetAccess ? { level: toolsetAccess } : undefined}>
		<Select items={LEVELS} bind:value={() => access, (v) => v && (access = v as McpAccess)} />
		{#if access}
			<p class="text-2xs text-secondary">{ACCESS_HINTS[access]}</p>
		{/if}
		{@render belowAccess?.()}
	</McpAccessSection>
	{@render afterAccess?.()}
	{#if allowFolderScopes && access !== 'selected' && availableFolders.length > 0}
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">
				Folder scope <span class="font-normal text-secondary">(optional)</span>
			</span>
			<MultiSelect
				items={safeSelectItems(availableFolders)}
				bind:value={selectedFolders}
				placeholder="All accessible folders"
			/>
			<p class="text-2xs text-secondary">
				Restricts session tools to items inside the chosen folders.
			</p>
		</div>
	{/if}
	{#if sessionOnly}
		<p class="text-2xs text-secondary">
			Want to expose specific scripts or flows as dedicated MCP tools? Define an
			<a href="{base}/mcp" class="text-accent hover:underline font-medium">MCP Toolset</a>
			with its own endpoint URL.
		</p>
	{/if}
	{#if access === 'selected'}
		<!-- A selection names paths of one workspace, so switching workspace starts it over. -->
		{#key workspaceId}
			<McpScopeSelector {workspaceId} bind:scope={selection} initialScope={initialSelection} />
		{/key}
	{/if}
</div>
