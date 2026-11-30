<script lang="ts">
	import Select from '$lib/components/select/Select.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import McpScopeSelector from '$lib/components/mcp/McpScopeSelector.svelte'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
	import type { McpRoleSetting } from '$lib/gen'
	import { MCP_ROLE_LIMIT_LABELS, mcpSettingError } from '$lib/workspaceRoles'

	type Access = McpRoleSetting['access']

	interface Props {
		setting: McpRoleSetting | undefined
		/** The limit of the layer below, which an unset `setting` inherits. */
		instanceLimit?: McpRoleSetting
		/** Whether the role may run anything; undefined while not known. */
		canRun?: boolean
		/** The workspace overriding the role. Without one the role is the instance's, which cannot
		 * choose scripts and flows: their paths are a workspace's. */
		workspace?: string
		/** Without a valid license a stored setting keeps applying and can only be removed. */
		frozen?: boolean
		disabled?: boolean
		onchange: (setting: McpRoleSetting | undefined) => void
	}

	let {
		setting,
		instanceLimit,
		canRun,
		workspace,
		frozen = false,
		disabled = false,
		onchange
	}: Props = $props()

	const INHERIT = 'inherit'

	function limitLabel(access: Access): string {
		return access === 'follow_role' ? '' : MCP_ROLE_LIMIT_LABELS[access]
	}

	function inheritedLabel(limit: McpRoleSetting): string {
		const label = limitLabel(limit.access)
		return `From instance (${label.charAt(0).toLowerCase()}${label.slice(1)})`
	}

	const effective = $derived(setting ?? instanceLimit)
	const limited = $derived(effective != undefined && effective.access !== 'follow_role')

	// Both run, so a role that cannot run gets nothing from them. One that is stored stays
	// selectable, with a hint.
	const RUNS = ['read_run', 'runnables']
	const runRedundant = (value: string) =>
		canRun === false && RUNS.includes(value) && setting?.access !== value

	const items = $derived([
		...(instanceLimit ? [{ value: INHERIT, label: inheritedLabel(instanceLimit) }] : []),
		...Object.entries(MCP_ROLE_LIMIT_LABELS)
			.filter(
				([value]) => value === setting?.access || (!frozen && (workspace || value !== 'runnables'))
			)
			.map(([value, label]) => ({
				value,
				label,
				...(runRedundant(value)
					? { disabled: true, subtitle: 'This role cannot run scripts and flows' }
					: {})
			}))
	])

	const error = $derived(mcpSettingError(setting, !workspace))

	// Frozen, a stored setting can only be removed, so the toggle works only where removing it is
	// what flips it. Elsewhere the select's first entry removes it.
	const toggleDisabled = $derived(
		disabled || (frozen && (!setting || limited === (instanceLimit != undefined)))
	)

	function setLimited(on: boolean) {
		if (on === limited) return
		if (frozen || (on && instanceLimit)) return onchange(undefined)
		if (on) return onchange({ access: canRun === false ? 'read_only' : 'read_run' })
		onchange(instanceLimit ? { access: 'follow_role' } : undefined)
	}

	function setAccess(value: string) {
		if (value === (setting?.access ?? INHERIT)) return
		onchange(value === INHERIT ? undefined : { access: value as Access })
	}

	function setPaths(scripts: string[], flows: string[]) {
		// Compared as sets: the selector rewrites the order of the paths it was given.
		const key = (s: string[] | undefined) => JSON.stringify([...(s ?? [])].sort())
		if (key(scripts) === key(setting?.scripts) && key(flows) === key(setting?.flows)) return
		onchange({ access: 'runnables', scripts, flows })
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

<div class="flex flex-col gap-2">
	<div class="flex items-center gap-4">
		<div class="flex flex-col grow min-w-0">
			<span class="text-xs font-semibold text-emphasis">Limit MCP access</span>
			<span class="text-2xs text-secondary">
				Restrict what an AI client may do for members of this role, admins holding it included. A
				limit never gives more than the role allows. Does not affect the chat in Windmill.
			</span>
		</div>
		<!-- Lines up with the toggles and status column of RoleCapabilitiesEditor. -->
		<div class="flex justify-end w-60 shrink-0">
			<Toggle
				size="xs"
				ariaLabel="Limit MCP access"
				disabled={toggleDisabled}
				bind:checked={() => limited, (on) => setLimited(on ?? false)}
			/>
		</div>
		<div class="w-32 shrink-0"></div>
	</div>
	{#if limited}
		<div class="w-72">
			<Select
				size="sm"
				{items}
				disabled={disabled || (frozen && !setting)}
				bind:value={() => setting?.access ?? INHERIT, (v) => v && setAccess(v)}
			/>
		</div>
		{#if canRun === false && effective?.access === 'read_run'}
			<span class="text-2xs text-secondary">
				This role cannot run scripts and flows, so its members get read only.
			</span>
		{:else if canRun === false && effective?.access === 'runnables'}
			<span class="text-2xs text-secondary">
				This role cannot run scripts and flows, so its members get no tools.
			</span>
		{/if}
	{/if}
	{#if setting?.access === 'runnables'}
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
			</div>
		{/if}
		{#if workspace && !error}
			<div class="flex flex-col gap-1">
				<span class="text-2xs text-secondary">
					The URL to share with members of this role. They sign in and get these as tools.
				</span>
				<ClipboardPanel content={`${apiBaseUrl('mcp')}/api/mcp/w/${workspace}/mcp`} size="sm" />
			</div>
		{/if}
		{#if error}
			<span class="text-2xs text-red-600 dark:text-red-400">{error}</span>
		{/if}
	{/if}
</div>
