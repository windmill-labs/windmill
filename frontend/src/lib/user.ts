import { UserService } from '$lib/gen'
import type { UserExt } from './stores.js'
import { mapUserToUserExt } from './userExt'

async function fetchUserExt(workspace: string): Promise<UserExt> {
	return mapUserToUserExt(await UserService.whoami({ workspace }), workspace)
}

export async function getUserExt(workspace: string): Promise<UserExt | undefined> {
	try {
		return await fetchUserExt(workspace)
	} catch (error) {
		return undefined
	}
}

// What a background re-check of the session's user found. Only `signed_out` and `no_access`
// say something about the user: any other failure (network, 5xx, a proxy) is no evidence, and
// clearing the user on it blanks the whole UI behind "Loading user..." until a retry lands.
export type UserRecheck =
	| { kind: 'user'; user: UserExt }
	| { kind: 'signed_out' }
	| { kind: 'no_access' }
	| { kind: 'failed' }

export async function recheckUserExt(workspace: string): Promise<UserRecheck> {
	try {
		return { kind: 'user', user: await fetchUserExt(workspace) }
	} catch (e) {
		if ((e as { status?: number })?.status !== 401) return { kind: 'failed' }
	}
	// The workspace whoami answers 401 both for a dead session and for a session the
	// workspace refuses; the global one tells them apart.
	try {
		await UserService.globalWhoami()
		return { kind: 'no_access' }
	} catch (e) {
		return (e as { status?: number })?.status === 401 ? { kind: 'signed_out' } : { kind: 'failed' }
	}
}

// A role gate must be able to tell "not this role" from "we don't know": a lookup that
// failed is no evidence about the user, so callers need to fall back rather than infer.
export type RoleLookup = { kind: 'resolved'; user: UserExt } | { kind: 'lookup_failed' }

// `whoami` for a workspace other than the one being browsed. Memoized because a
// per-workspace role gate can sit on a hot path. Only successes are kept, so a transient
// error doesn't stick, and they expire so a role edited elsewhere lands without a reload.
const WORKSPACE_ROLE_TTL_MS = 5 * 60_000
const workspaceRoleCache = new Map<string, { at: number; lookup: Promise<RoleLookup> }>()

export function getWorkspaceRole(workspace: string): Promise<RoleLookup> {
	const cached = workspaceRoleCache.get(workspace)
	if (cached && Date.now() - cached.at < WORKSPACE_ROLE_TTL_MS) return cached.lookup
	const lookup: Promise<RoleLookup> = fetchUserExt(workspace).then(
		(user) => ({ kind: 'resolved', user }),
		() => {
			// Evict only our own entry: a slow failure must not drop the retry that replaced it.
			if (workspaceRoleCache.get(workspace)?.lookup === lookup) workspaceRoleCache.delete(workspace)
			return { kind: 'lookup_failed' }
		}
	)
	workspaceRoleCache.set(workspace, { at: Date.now(), lookup })
	return lookup
}

/** Admin of `workspace`, which may not be the navigated one; an unknown user is not. */
export async function isAdminIn(workspace: string): Promise<boolean> {
	const role = await getWorkspaceRole(workspace)
	return role.kind === 'resolved' && !!(role.user.is_admin || role.user.is_super_admin)
}

/** Roles are per-identity, so anything that changes who is logged in must drop this. */
export function clearWorkspaceRoleCache(): void {
	workspaceRoleCache.clear()
}
