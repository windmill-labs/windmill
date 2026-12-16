<script lang="ts">
	import { encodePathParam } from '$lib/apiPathParams'
	import Select from '$lib/components/select/Select.svelte'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
	import McpScopeSelector from '$lib/components/mcp/McpScopeSelector.svelte'
	import type { McpRoleSetting, RoleCapabilities } from '$lib/gen'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import { Alert, Badge, Button } from '$lib/components/common'
	import { base } from '$app/paths'
	import { ExternalLink, Eye, Pen, RotateCcw } from 'lucide-svelte'
	import {
		MCP_ROLE_INSTRUCTIONS_MAX_CHARS,
		MCP_ROLE_LIMIT_LABELS,
		mcpSettingError
	} from '$lib/workspaceRoles'

	type Access = McpRoleSetting['access']

	interface Props {
		setting: McpRoleSetting | undefined
		/** The limit of the layer below, which an unset `setting` inherits. */
		instanceLimit?: McpRoleSetting
		/** The role is the instance's, overridden here: unset follows the instance's setting. */
		inherits?: boolean
		/** What the role allows; undefined while not known. */
		caps?: RoleCapabilities
		/** The workspace overriding the role. Without one the role is the instance's, which cannot
		 * choose scripts and flows: their paths are a workspace's. */
		workspace?: string
		/** Without a valid license a stored setting keeps applying and can only be removed. */
		frozen?: boolean
		disabled?: boolean
		/** What the reset goes back to, as RoleCapabilitiesEditor's `baseName` names it. */
		baseName?: string
		onchange: (setting: McpRoleSetting | undefined) => void
	}

	let {
		setting,
		instanceLimit,
		inherits = false,
		baseName = inherits ? 'instance' : 'default',
		caps,
		workspace,
		frozen = false,
		disabled = false,
		onchange
	}: Props = $props()

	const INHERIT = 'inherit'
	const ROLE = 'follow_role'

	const canRun = $derived(caps?.run)

	let open = $state(false)

	function limitLabel(access: Access): string {
		return access === ROLE ? 'What the role allows' : MCP_ROLE_LIMIT_LABELS[access]
	}

	function inheritedLabel(limit: McpRoleSetting): string {
		const label = limitLabel(limit.access)
		return `From instance (${label.charAt(0).toLowerCase()}${label.slice(1)})`
	}

	const effective = $derived(setting?.access ?? instanceLimit?.access ?? ROLE)
	const effectiveAllowToolsets = $derived(
		effective !== 'off' &&
			(setting !== undefined
				? (setting.allow_toolsets ?? true)
				: (instanceLimit?.allow_toolsets ?? true))
	)
	// Unset follows the layer below: the instance's setting, or the role itself.
	const unset = $derived(inherits ? INHERIT : ROLE)
	const selected = $derived(setting?.access ?? unset)

	// Session-only profiles for new configs; legacy `runnables` stays visible only if already stored.
	const lowers = (value: Access) =>
		value === 'off' || value === 'read_only' || (canRun !== false && value === 'read_run')

	const items = $derived(
		[
			...(inherits ? [INHERIT] : []),
			ROLE,
			...(Object.keys(MCP_ROLE_LIMIT_LABELS) as Access[]).filter(
				(value) => value === setting?.access || (!frozen && lowers(value))
			)
		]
			// Frozen, a stored setting can only be removed.
			.filter((value) => !frozen || value === selected || value === unset)
			.filter((value, i, all) => all.indexOf(value) === i)
			.map((value) => ({
				value,
				label:
					value === INHERIT
						? inheritedLabel(instanceLimit ?? { access: ROLE })
						: limitLabel(value as Access)
			}))
	)

	const error = $derived(mcpSettingError(setting, !workspace))

	const joined = (items: string[]) =>
		items.length > 1 ? `${items.slice(0, -1).join(', ')} and ${items.at(-1)}` : (items[0] ?? '')

	// What members of the role get, in the role's own terms: an operator on no limit is served the
	// full toolset, but only what the role allows works.
	const gets = $derived.by(() => {
		if (effective === 'off') return 'Nothing: members of this role cannot connect an AI client.'
		if (canRun === false) {
			if (effective === 'runnables') return 'No tools: this role cannot run scripts and flows.'
			// Workspace admins holding the role run all the same, unless read only holds them.
			return effective === 'read_only'
				? 'Explore and read. Nothing is run.'
				: 'Explore and read. Nothing is run, except by workspace admins holding this role.'
		}
		if (effective === 'runnables') return 'These scripts and flows, each as its own tool.'
		if (effective === 'read_only') return 'Explore and read. Nothing is run.'
		if (effective === 'read_run') return 'Explore, and run deployed scripts, flows and agents.'
		if (!caps) return 'Everything the role allows.'
		const builds = [
			...(caps.code ? ['scripts'] : []),
			...(caps.flows !== 'none' ? ['flows'] : []),
			...(caps.apps !== 'none' ? ['apps'] : [])
		]
		const manages = [
			...(caps.manage_schedules ? ['schedules'] : []),
			...(caps.manage_triggers ? ['triggers'] : [])
		]
		return [
			'Explore, run',
			...(builds.length ? [`build ${joined(builds)}`] : []),
			...(manages.length ? [`manage ${joined(manages)}`] : [])
		]
			.join(', ')
			.concat(builds.length ? '.' : '. No building.')
	})

	// Under the row's description: the paths offered, or what the setting leaves members. The
	// setting itself is the row's value, and where it comes from the status column's.
	const details = $derived.by(() => {
		const paths = [...(setting?.scripts ?? []), ...(setting?.flows ?? [])]
		return effective === 'runnables' && setting?.access === 'runnables' && canRun !== false
			? [
					paths.length > 3
						? `${paths.slice(0, 3).join(', ')} and ${paths.length - 3} more`
						: joined(paths),
					...(setting.instructions?.trim() ? ['with instructions'] : [])
				].join(', ')
			: // Following the role, what members get is the capabilities listed above.
				effective === ROLE && canRun !== false
				? ''
				: gets
	})

	const showUrls = $derived(
		effective === 'runnables' ? !!workspace && !error && canRun !== false : effective !== 'off'
	)

	const globalUrl = $derived(`${apiBaseUrl('mcp')}/api/mcp`)
	const workspaceUrl = $derived(workspace ? `${apiBaseUrl('mcp')}/api/mcp/w/${encodePathParam('workspace', workspace ?? '')}/mcp` : '')

	function setAccess(value: string) {
		if (value === selected) return
		if (value === INHERIT) return onchange(undefined)
		const nextAllowToolsets =
			value === 'off'
				? false
				: effective === 'off'
					? true
					: (setting?.allow_toolsets ?? instanceLimit?.allow_toolsets ?? true)
		// Over an instance role, following the role is stored: it holds whatever the instance sets.
		if (value === ROLE) {
			return onchange(
				inherits || !nextAllowToolsets
					? { access: ROLE, allow_toolsets: nextAllowToolsets }
					: undefined
			)
		}
		onchange({ access: value as Access, allow_toolsets: nextAllowToolsets })
	}

	function setAllowToolsets(allowed: boolean) {
		const nextAccess = setting?.access ?? (inherits ? (instanceLimit?.access ?? ROLE) : ROLE)
		if (!inherits && nextAccess === ROLE && allowed) {
			return onchange(undefined)
		}
		onchange({
			...(setting ?? { access: nextAccess }),
			access: nextAccess,
			allow_toolsets: allowed
		})
	}

	function setPaths(scripts: string[], flows: string[]) {
		// Compared as sets: the selector rewrites the order of the paths it was given.
		const key = (s: string[] | undefined) => JSON.stringify([...(s ?? [])].sort())
		if (key(scripts) === key(setting?.scripts) && key(flows) === key(setting?.flows)) return
		onchange({ ...setting, access: 'runnables', scripts, flows })
	}

	function setInstructions(text: string) {
		if (setting?.access !== 'runnables' || text === (setting.instructions ?? '')) return
		// Not trimmed here, or typing a leading space would clear the field; the server trims.
		onchange({ ...setting, instructions: text || undefined })
	}

	function parsePaths(text: string): string[] {
		return text
			.split(',')
			.map((p) => p.trim())
			.filter((p) => p.length > 0)
	}

	function scopeOf(s: McpRoleSetting | undefined): string {
		return [
			...(s?.scripts?.length ? [`mcp:scripts:${s.scripts.join(',')}`] : []),
			...(s?.flows?.length ? [`mcp:flows:${s.flows.join(',')}`] : [])
		].join(' ')
	}

	function pathsOf(scope: string, kind: 'scripts' | 'flows'): string[] {
		const prefix = `mcp:${kind}:`
		const part = scope.split(' ').find((p) => p.startsWith(prefix))
		return part ? parsePaths(part.slice(prefix.length)) : []
	}
</script>

{#snippet urls()}
	{#if effective === 'runnables'}
		{#if workspace && !error && canRun !== false}
			<div class="flex flex-col gap-1">
				<span class="text-2xs font-semibold text-emphasis">URL for members of this role</span>
				<ClipboardPanel content={workspaceUrl} size="sm" />
				<span class="text-2xs text-secondary">
					They add it to their AI client and sign in. The global URL does not serve these tools.
				</span>
			</div>
		{/if}
	{:else if effective !== 'off'}
		{#if workspace}
			<div class="flex flex-col gap-1">
				<span class="text-2xs font-semibold text-emphasis">URL for this workspace</span>
				<ClipboardPanel content={workspaceUrl} size="sm" />
				<span class="text-2xs font-semibold text-emphasis">URL for several workspaces</span>
				<ClipboardPanel content={globalUrl} size="sm" />
				<span class="text-2xs text-secondary">
					Members add one to their AI client and sign in. With the second, they choose the
					workspaces then.
				</span>
			</div>
		{:else}
			<div class="flex flex-col gap-1">
				<span class="text-2xs font-semibold text-emphasis">URL for members</span>
				<ClipboardPanel content={globalUrl} size="sm" />
				<span class="text-2xs text-secondary">
					They add it to their AI client, sign in and choose the workspaces. Each workspace also has
					its own URL, in its role settings.
				</span>
			</div>
		{/if}
	{/if}
{/snippet}

<!-- A section and rows shaped like RoleCapabilitiesEditor's, so the role reads as one list. -->
<div class="flex flex-col divide-y">
	<span class="text-xs font-semibold text-secondary pb-1">MCP</span>
	<!-- One item for the divider: the URLs belong to the row above them. -->
	<div class="flex flex-col gap-1 pb-1.5">
		<div class="flex items-center gap-4 pt-1.5">
			<div class="flex flex-col grow min-w-0">
				<span class="text-xs font-semibold text-emphasis">Session MCP</span>
				<span class="text-2xs text-secondary">
					What an AI client may do in a Windmill MCP session (<code class="text-2xs">/api/mcp</code>)
					for members of this role.
				</span>
				{#if details}
					<span class="text-2xs text-secondary">{details}</span>
				{/if}
				{#if error}
					<span class="text-2xs text-red-600 dark:text-red-400">{error}</span>
				{/if}
			</div>
			<div class="flex justify-end w-60 shrink-0 min-w-0">
				<Button
					variant="default"
					unifiedSize="sm"
					endIcon={{ icon: frozen || disabled ? Eye : Pen }}
					title={frozen || disabled ? 'View MCP access' : 'Edit MCP access'}
					onclick={() => (open = true)}
				>
					<span class="truncate">{limitLabel(effective)}</span>
				</Button>
			</div>
			<div class="flex items-center justify-end gap-1 w-32 shrink-0">
				{#if setting}
					<Badge color="blue" verySmall>{inherits ? 'Overridden' : 'Set'}</Badge>
					<Button
						variant="subtle"
						unifiedSize="xs"
						iconOnly
						startIcon={{ icon: RotateCcw }}
						title="Reset to the {baseName} value"
						aria-label="Reset to the {baseName} value"
						{disabled}
						onclick={() => onchange(undefined)}
					/>
				{:else}
					<span class="text-2xs text-hint">{inherits ? 'From instance' : 'Default'}</span>
				{/if}
			</div>
		</div>
		{#if showUrls}
			{@render urls()}
		{/if}
	</div>
	<div class="flex items-center justify-between gap-4 py-2">
		<div class="flex flex-col grow min-w-0">
			<div class="flex items-center gap-2">
				<span class="text-xs font-semibold text-emphasis">MCP servers</span>
				<a
					href="{base}/mcp"
					class="inline-flex items-center gap-0.5 text-2xs font-medium text-accent hover:underline"
				>
					Manage MCP servers
					<ExternalLink size={10} />
				</a>
			</div>
			<span class="text-2xs text-secondary">
				Allow members of this role to connect to workspace MCP servers
				(<code class="text-2xs">/api/mcp/w/&lt;workspace&gt;/mcp/&lt;path&gt;</code>). Folder and
				item permissions still control which MCP servers each member can access.
			</span>
		</div>
		<div class="shrink-0">
			<Toggle
				checked={effectiveAllowToolsets}
				disabled={disabled || frozen || effective === 'off'}
				size="sm"
				on:change={(e) => setAllowToolsets(e.detail)}
			/>
		</div>
	</div>
</div>

<Modal
	bind:open
	title="MCP access"
	description="What an AI client may do for members of this role, admins holding it included, at most what the role allows. Does not affect the chat in Windmill."
	cancelText="Done"
	enterConfirms={false}
	class="sm:max-w-3xl"
>
	<div class="flex flex-col gap-3">
		<div class="flex flex-col gap-1">
			<span class="text-xs font-semibold text-emphasis">Session MCP access</span>
			<Select
				size="sm"
				{items}
				disabled={disabled || (frozen && !setting)}
				bind:value={() => selected, (v) => v && setAccess(v)}
			/>
		</div>
		<span class="text-2xs text-primary">
			<span class="font-semibold">Members get:</span>
			{gets}
		</span>
		<div class="flex items-center justify-between gap-3 rounded-md border border-light px-3 py-2">
			<div class="flex flex-col">
				<span class="text-xs font-semibold text-emphasis">Allow MCP servers</span>
				<span class="text-2xs text-secondary">
					Let members call workspace MCP servers they have folder access to.
					<a href="{base}/mcp" class="text-accent hover:underline font-medium">Manage MCP servers</a>
				</span>
			</div>
			<Toggle
				checked={effectiveAllowToolsets}
				disabled={disabled || frozen || effective === 'off'}
				size="sm"
				on:change={(e) => setAllowToolsets(e.detail)}
			/>
		</div>
		{#if setting?.access === 'runnables'}
			<Alert type="info" title="Legacy runnables-as-tools role override" size="xs">
				Runnables-as-tools are now defined as <a href="{base}/mcp" class="underline font-medium"
					>MCP servers</a
				> with their own URLs and folder permissions. This legacy override still works for existing clients;
				switch Session MCP above to migrate.
			</Alert>
			{#if frozen || disabled}
				<span class="text-2xs text-secondary font-mono break-all">
					{[...(setting.scripts ?? []), ...(setting.flows ?? [])].join(', ')}
				</span>
			{:else if workspace}
				<div class="rounded-md border p-3">
					<McpScopeSelector
						workspaceId={workspace}
						pathsOnly
						initialScope={scopeOf(setting)}
						bind:scope={
							() => scopeOf(setting),
							(scope) => setPaths(pathsOf(scope, 'scripts'), pathsOf(scope, 'flows'))
						}
					/>
					<!-- Here rather than in the picker: its other users, the sign-in and token forms, set
				     no instructions. -->
					<div class="flex flex-col gap-2 mt-4 pt-4 border-t border-surface-hover">
						<span class="block text-xs font-semibold">Instructions for the AI client</span>
						<TextInput
							underlyingInputEl="textarea"
							bind:value={
								() => setting?.instructions ?? '', (v) => setInstructions(String(v ?? ''))
							}
							inputProps={{
								rows: 2,
								maxlength: MCP_ROLE_INSTRUCTIONS_MAX_CHARS,
								placeholder:
									'Optional, e.g. Always confirm the customer ID before running a refund.'
							}}
							class="min-h-10 resize-y"
							size="sm"
						/>
						<span class="text-2xs text-secondary">
							Guidance for the AI client across these tools. Describe what each script or flow does
							in its own description.
						</span>
					</div>
				</div>
			{/if}
			{#if error}
				<span class="text-2xs text-red-600 dark:text-red-400">{error}</span>
			{/if}
			{#if (frozen || disabled) && setting.instructions?.trim()}
				<div class="flex flex-col gap-1">
					<span class="text-xs font-semibold">Instructions for the AI client</span>
					<span class="text-2xs text-secondary whitespace-pre-wrap">{setting.instructions}</span>
				</div>
			{/if}
		{/if}
	</div>
</Modal>
