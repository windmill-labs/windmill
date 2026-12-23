import {
	WorkspaceService,
	type AuthorLevel,
	type EffectiveRole,
	type HubAccess,
	type HubAccessList,
	type RoleHub,
	type McpRoleSetting,
	type RoleCapabilities,
	type RoleCapabilitiesPatch,
	type RoleDefinition,
	type RoleVisibility,
	type WorkspaceRoles
} from '$lib/gen'

/** Not a role: the `is_admin` flag, offered next to the roles wherever a member's access is picked. */
export const ADMIN_ROLE = 'admin'

export const DEVELOPER_ROLE = 'developer'
export const OPERATOR_ROLE = 'operator'

export const VISIBILITY_KEYS: { key: keyof RoleVisibility; label: string }[] = [
	{ key: 'runs', label: 'Runs' },
	{ key: 'schedules', label: 'Schedules' },
	{ key: 'resources', label: 'Resources' },
	{ key: 'variables', label: 'Variables' },
	{ key: 'assets', label: 'Assets' },
	{ key: 'triggers', label: 'Triggers' },
	{ key: 'audit_logs', label: 'Audit logs' },
	{ key: 'groups', label: 'Groups' },
	{ key: 'folders', label: 'Folders' },
	{ key: 'workers', label: 'Workers' }
]

const ALL_VISIBLE: RoleVisibility = {
	runs: true,
	schedules: true,
	resources: true,
	variables: true,
	assets: true,
	triggers: true,
	audit_logs: true,
	groups: true,
	folders: true,
	workers: true
}

/** How many capabilities let the role pick scripts. */
export function pickingWays(caps: RoleCapabilities): number {
	return [
		caps.flows !== 'none',
		caps.apps !== 'none',
		caps.manage_schedules,
		caps.manage_triggers
	].filter(Boolean).length
}

/** Mirrors `RoleCapabilities::picks_scripts`: only such a role without code gets Hub scripts. */
export function picksScripts(caps: RoleCapabilities): boolean {
	return pickingWays(caps) > 0
}

/** `HUB_DEFAULT_KEY` in `windmill_common::roles`: a list's level for the integrations it does not
 *  name, those the Hub adds later included. */
export const HUB_DEFAULT_KEY = '*'

/** What a role without code may use from the Hub, as `EffectiveRole::hub_allowance` decides, with
 *  `"all"` as the list it stands for. */
export function hubAllowance(caps: RoleCapabilities, hub: RoleHub | undefined): HubAccessList {
	if (!picksScripts(caps) || hub === undefined) return {}
	return hub === 'all' ? { [HUB_DEFAULT_KEY]: 'write' } : hub
}

/** The level `list` gives `integration`, lowercased. */
export function hubLevel(list: HubAccessList, integration: string): HubAccess {
	return list[integration] ?? list[HUB_DEFAULT_KEY] ?? 'none'
}

// Mirror `RoleCapabilities::FULL` and `RoleCapabilities::OPERATOR` in `windmill_common::roles`.
export const FULL_CAPABILITIES: RoleCapabilities = {
	code: true,
	flows: 'full',
	apps: 'full',
	manage_schedules: true,
	manage_triggers: true,
	run: true,
	fork: true,
	fork_data: false,
	visibility: ALL_VISIBLE
}

/** `RoleCapabilities::ADMIN`: an admin also holds `fork_data`, which no role gets by default. */
export const ADMIN_CAPABILITIES: RoleCapabilities = { ...FULL_CAPABILITIES, fork_data: true }

const OPERATOR_CAPABILITIES: RoleCapabilities = {
	code: false,
	flows: 'none',
	apps: 'none',
	manage_schedules: true,
	manage_triggers: true,
	run: true,
	fork: false,
	fork_data: false,
	visibility: ALL_VISIBLE
}

export const DEFAULT_INSTANCE_ROLES: RoleDefinition[] = [
	{ name: DEVELOPER_ROLE, label: 'Developer', capabilities: {} },
	{ name: OPERATOR_ROLE, label: 'Operator', capabilities: {} }
]

/** What a role named `name` holds before any configuration: `RoleCapabilities::base_for`. */
export function baseCapabilitiesFor(name: string): RoleCapabilities {
	return applyCapabilitiesPatch(
		name === DEVELOPER_ROLE ? FULL_CAPABILITIES : OPERATOR_CAPABILITIES,
		undefined
	)
}

export function applyCapabilitiesPatch(
	base: RoleCapabilities,
	patch: RoleCapabilitiesPatch | undefined
): RoleCapabilities {
	// Spread rather than `structuredClone`: `base` may be a Svelte state proxy, which cannot be cloned.
	const out: RoleCapabilities = { ...base, visibility: { ...base.visibility } }
	if (!patch) return out
	// `!= null`: a stored `null` deserializes to `None` server-side, so it is unset like `undefined`.
	if (patch.code != null) out.code = patch.code
	if (patch.flows != null) out.flows = patch.flows
	if (patch.apps != null) out.apps = patch.apps
	if (patch.manage_schedules != null) out.manage_schedules = patch.manage_schedules
	if (patch.manage_triggers != null) out.manage_triggers = patch.manage_triggers
	if (patch.run != null) out.run = patch.run
	if (patch.fork != null) out.fork = patch.fork
	if (patch.fork_data != null) out.fork_data = patch.fork_data
	for (const { key } of VISIBILITY_KEYS) {
		const v = patch.visibility?.[key]
		if (v != null) out.visibility[key] = v
	}
	return out
}

/** `RoleCapabilities::is_restricted`: visibility and `fork` are left out. */
export function capabilitiesRestricted(caps: RoleCapabilities): boolean {
	return (
		!caps.code ||
		caps.flows !== 'full' ||
		caps.apps !== 'full' ||
		!caps.manage_schedules ||
		!caps.manage_triggers ||
		!caps.run
	)
}

/**
 * `patch` over `base` as `RoleCapabilities::resolve` does it: a `fork` that neither `patch` nor a
 * layer under it sets is granted exactly to an unrestricted role. `forkSetBelow` says whether a
 * layer `base` already includes sets it.
 */
export function resolveCapabilities(
	base: RoleCapabilities,
	patch: RoleCapabilitiesPatch | undefined,
	forkSetBelow: boolean
): RoleCapabilities {
	const out = applyCapabilitiesPatch(base, patch)
	if (patch?.fork == null && !forkSetBelow) out.fork = !capabilitiesRestricted(out)
	return out
}

/** Whether a server-resolved role's `fork` was set by a layer rather than derived. The listing
 * does not say, so a value the fallback would have given anyway reads as derived. */
export function forkLooksSet(caps: RoleCapabilities): boolean {
	return caps.fork !== !capabilitiesRestricted(caps)
}

/** The error the server raises for these capabilities, if any (`RoleCapabilities::validate`). */
export function capabilitiesError(caps: RoleCapabilities): string | undefined {
	if (!caps.code && (caps.flows === 'full' || caps.apps === 'full')) {
		return 'Full flow or app authoring requires the code capability'
	}
	return undefined
}

/** `validate_role_name` in `windmill_common::roles`. */
export function roleNameError(name: string): string | undefined {
	if (name === ADMIN_ROLE) return 'The name admin is reserved'
	if (!/^[a-z0-9_-]{1,50}$/.test(name)) {
		return 'Use 1 to 50 lowercase letters, digits, underscores or hyphens'
	}
	return undefined
}

/** A patch with no key set, so it is dropped rather than stored as `{}`. */
export function isEmptyPatch(patch: RoleCapabilitiesPatch | undefined): boolean {
	if (!patch) return true
	const { visibility, ...rest } = patch
	return (
		Object.values(rest).every((v) => v == null) &&
		Object.values(visibility ?? {}).every((v) => v == null)
	)
}

/**
 * What `parse_instance_roles` would refuse in a `workspace_roles` value, keyed `<index>.name`,
 * `<index>.capabilities` or `list`. An unset value is the defaults and always valid.
 */
export function workspaceRolesErrors(value: unknown): Record<string, string> {
	if (value == undefined) return {}
	if (!Array.isArray(value)) return { list: 'Expected a list of roles' }
	if (value.length === 0) return { list: 'Keep at least one role' }
	const errors: Record<string, string> = {}
	const seen = new Set<string>()
	value.forEach((r: RoleDefinition, i) => {
		const nameError = roleNameError(r?.name ?? '')
		if (nameError) errors[`${i}.name`] = nameError
		else if (seen.has(r.name)) errors[`${i}.name`] = 'Another role has this name'
		seen.add(r?.name)
		const capsError =
			capabilitiesError(
				applyCapabilitiesPatch(baseCapabilitiesFor(r?.name ?? ''), r?.capabilities)
			) ?? mcpSettingError(r?.mcp, true)
		if (capsError) errors[`${i}.capabilities`] = capsError
	})
	return errors
}

/** Whether `roles` is the default list, which is stored as no value at all. */
export function isDefaultInstanceRoles(roles: RoleDefinition[]): boolean {
	return (
		roles.length === DEFAULT_INSTANCE_ROLES.length &&
		roles.every(
			(r, i) =>
				r.name === DEFAULT_INSTANCE_ROLES[i].name &&
				(r.label ?? '') === DEFAULT_INSTANCE_ROLES[i].label &&
				isEmptyPatch(r.capabilities) &&
				r.mcp == null &&
				r.hub == null
		)
	)
}

/** What the server would refuse in the MCP setting of a workspace's role, or of an instance role. */
export function mcpSettingError(
	setting: McpRoleSetting | undefined,
	instance = false
): string | undefined {
	if (instance && setting?.access === 'runnables') {
		return 'Specific scripts and flows are chosen per workspace, in its role overrides.'
	}
	return setting?.access === 'runnables' && !setting.scripts?.length && !setting.flows?.length
		? 'Choose at least one script or flow to offer over MCP.'
		: undefined
}

/** `MCP_ROLE_INSTRUCTIONS_MAX_CHARS` in windmill-common's roles.rs. */
export const MCP_ROLE_INSTRUCTIONS_MAX_CHARS = 2000

/** The settings that limit something. `follow_role` is the absence of a limit. */
export const MCP_ROLE_LIMIT_LABELS: Record<
	Exclude<McpRoleSetting['access'], 'follow_role'>,
	string
> = {
	read_run: 'Read and run',
	read_only: 'Read only',
	runnables: 'Specific scripts and flows as tools (legacy)',
	off: 'No Windmill MCP'
}

export function authorLevelLabel(level: AuthorLevel): string {
	return level === 'none' ? 'None' : level === 'compose' ? 'Compose' : 'Full'
}

export async function loadWorkspaceRoles(workspace: string): Promise<WorkspaceRoles> {
	return await WorkspaceService.listWorkspaceRoles({ workspace })
}

/**
 * The role a new member gets when none is picked: `developer` while the workspace defines it,
 * the first role otherwise, as the server picks one.
 */
export function defaultRoleName(roles: EffectiveRole[] | undefined): string {
	if (!roles?.length || roles.some((r) => r.name === DEVELOPER_ROLE)) return DEVELOPER_ROLE
	return roles[0].name
}

/** `value` while the workspace still defines it (or it is Admin), the default role otherwise. */
export function validRoleOr(roles: EffectiveRole[] | undefined, value: string | undefined): string {
	if (value === ADMIN_ROLE || (value && (!roles || roles.some((r) => r.name === value)))) {
		return value
	}
	return defaultRoleName(roles)
}

/** Role picker items: the workspace's roles in their order, then Admin. */
export function roleItems(
	roles: EffectiveRole[] | undefined,
	opts: { admin?: boolean } = {}
): { label: string; value: string }[] {
	const items = (roles ?? []).map((r) => ({ label: r.label, value: r.name }))
	if (opts.admin ?? true) items.push({ label: 'Admin', value: ADMIN_ROLE })
	return items
}

export function roleLabel(roles: EffectiveRole[] | undefined, name: string | undefined): string {
	if (!name) return ''
	if (name === ADMIN_ROLE) return 'Admin'
	return roles?.find((r) => r.name === name)?.label ?? name
}

/** The picker value of a member, invite or mapping: `admin` for an admin, its role otherwise. */
export function pickerValue(m: { is_admin?: boolean; role?: string; operator?: boolean }): string {
	if (m.is_admin) return ADMIN_ROLE
	return m.role ?? (m.operator ? OPERATOR_ROLE : DEVELOPER_ROLE)
}

/**
 * The fields a picked value is sent as. An admin keeps a role underneath the flag, `developer`
 * being what the server gives one when none is named; `operator` is set for servers that predate
 * roles.
 */
export function roleRequestFields(value: string): {
	is_admin: boolean
	operator: boolean
	role?: string
} {
	if (value === ADMIN_ROLE) return { is_admin: true, operator: false }
	return { is_admin: false, operator: value === OPERATOR_ROLE, role: value }
}
