import { get } from 'svelte/store'
import { userStore } from '$lib/stores'
import { getWorkspaceRole } from '$lib/user'
import { ResourceService } from '$lib/gen'
import type { Component } from 'svelte'
import { cachedProviderKey, rememberProviderKey } from './iconCache'
import { loadProviderIcon } from './providerIcon'

/** The principals an `extra_perms` entry can name to grant this user access. */
export type McpViewer = { username: string | undefined; pgroups: string[] }

/** Wide enough that a workspace's whole MCP catalog arrives at once: the filter
 * below runs after the server's LIMIT, so a short page could drop the viewer's
 * own rows while foreign `u/` rows fill it. */
export const MCP_LIST_PER_PAGE = 1000

/**
 * Whether the chat lists this MCP server. A server under another user's `u/`
 * prefix carries that person's credentials, and an admin's database role lets
 * the resource listing return it. Acting through it would call the provider
 * as them, so the chat only offers it when its owner shared it explicitly.
 */
export function isOwnOrSharedMcpPath(
	path: string,
	extraPerms: Record<string, unknown> | undefined,
	viewer: McpViewer
): boolean {
	if (!path.startsWith('u/')) return true
	if (viewer.username !== undefined && path.startsWith(`u/${viewer.username}/`)) return true
	if (!extraPerms) return false
	return (
		(viewer.username !== undefined && `u/${viewer.username}` in extraPerms) ||
		viewer.pgroups.some((g) => g in extraPerms)
	)
}

/**
 * The viewer's identity in `workspace`. Username and groups are per workspace,
 * and a session chat can operate on a workspace other than the one being
 * browsed, so `userStore` only answers when it describes that same workspace.
 * A failed lookup yields no username: every `u/` server is then hidden rather
 * than judged against another workspace's identity.
 */
export async function mcpViewer(workspace: string): Promise<McpViewer> {
	const u = get(userStore)
	if (u?.workspace_id === workspace) return { username: u.username, pgroups: u.pgroups ?? [] }
	const role = await getWorkspaceRole(workspace)
	if (role.kind === 'resolved') {
		return { username: role.user.username, pgroups: role.user.pgroups ?? [] }
	}
	return { username: undefined, pgroups: [] }
}

/** The workspace's `mcp` resources the chat may list for this viewer, on or off. */
export async function listVisibleMcpServers(
	workspace: string
): Promise<{ path: string; editedAt?: string; value?: unknown }[]> {
	const [resources, viewer] = await Promise.all([
		ResourceService.listResource({ workspace, resourceType: 'mcp', perPage: MCP_LIST_PER_PAGE }),
		mcpViewer(workspace)
	])
	return resources
		.filter((r) => isOwnOrSharedMcpPath(r.path, r.extra_perms, viewer))
		.map((r) => ({ path: r.path, editedAt: r.edited_at, value: r.value }))
}

/** Who serves a server (`providerKey`), from the local cache when the server is unchanged since
 * it was stored, else read off the resource's url. */
export async function serverProviderKey(
	workspace: string,
	path: string,
	editedAt?: string
): Promise<string | null | undefined> {
	const cached = cachedProviderKey(workspace, path, editedAt)
	if (cached !== undefined) return cached
	try {
		const resource = await ResourceService.getResource({ workspace, path })
		return rememberProviderKey(
			workspace,
			path,
			(resource.value as { url?: unknown } | undefined)?.url,
			editedAt
		)
	} catch {
		return undefined
	}
}

/** A server's provider icon; `undefined` draws the MCP logo. */
export async function loadServerIcon(
	workspace: string,
	path: string,
	editedAt?: string
): Promise<Component<any> | undefined> {
	return loadProviderIcon(await serverProviderKey(workspace, path, editedAt))
}
