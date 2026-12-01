<script lang="ts">
	import Select from '$lib/components/select/Select.svelte'
	import McpScopeSelector from '$lib/components/mcp/McpScopeSelector.svelte'
	import type { McpRoleSetting } from '$lib/gen'
	import { MCP_ROLE_ACCESS_LABELS, mcpSettingError } from '$lib/workspaceRoles'

	type Access = McpRoleSetting['access']

	interface Props {
		setting: McpRoleSetting | undefined
		/** The option leaving the setting to the layer below. */
		inheritedText: string
		/** The workspace overriding the role. Without one the role is the instance's, which cannot
		 * choose scripts and flows: their paths are a workspace's. */
		workspace?: string
		/** Without a valid license a stored setting keeps applying and can only be removed. */
		frozen?: boolean
		disabled?: boolean
		onchange: (setting: McpRoleSetting | undefined) => void
	}

	let { setting, inheritedText, workspace, frozen = false, disabled = false, onchange }: Props =
		$props()

	const INHERIT = 'inherit'

	const items = $derived([
		{ value: INHERIT, label: inheritedText },
		...Object.entries(MCP_ROLE_ACCESS_LABELS)
			.filter(
				([value]) =>
					value === setting?.access || (!frozen && (workspace || value !== 'runnables'))
			)
			.map(([value, label]) => ({ value, label }))
	])

	const error = $derived(mcpSettingError(setting, !workspace))

	function setAccess(value: string) {
		if (value === (setting?.access ?? INHERIT)) return
		if (value === INHERIT) return onchange(undefined)
		onchange({ access: value as Access })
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
			<span class="text-xs font-semibold text-emphasis">MCP access</span>
			<span class="text-2xs text-secondary">
				The most an AI client may do for members of this role, admins holding it included, whatever
				they grant it. Does not affect the chat in Windmill.
			</span>
		</div>
		<div class="w-72 shrink-0">
			<Select
				size="sm"
				{items}
				disabled={disabled || (frozen && !setting)}
				bind:value={() => setting?.access ?? INHERIT, (v) => setAccess(v ?? INHERIT)}
			/>
		</div>
	</div>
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
		{#if error}
			<span class="text-2xs text-red-600 dark:text-red-400">{error}</span>
		{/if}
	{/if}
</div>
