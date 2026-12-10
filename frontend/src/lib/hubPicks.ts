import { derived, get, type Readable } from 'svelte/store'
import type { RoleCapabilities, RoleHub } from '$lib/gen'
import { HUB_DEFAULT_KEY, hubAllowance, hubLevel } from '$lib/workspaceRoles'
import { capabilitiesInWorkspace, useRoleCapabilities } from '$lib/operatorWriteRights'
import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
import { disableHubStore, userWorkspaces } from '$lib/stores'
import { listHubIntegrationNames } from '$lib/components/displayNameLoaders'

export type HubPicks = {
	/** Whether the user gets the Hub at all. */
	hub: boolean
	/** For a role `allows` restricts, its setting as the `allowed` parameter of Windmill's script
	 *  search and Hub top scripts, which filter before the limit and score cut. */
	allowed: string | undefined
	/** Whether the user may pick a Hub script of integration `app`. An integration's chip asks
	 *  with `readOnly` true: the role can use it if it allows any of its scripts. */
	allows: (app: string, readOnly: boolean | undefined) => boolean
}

const EVERYTHING: HubPicks = {
	hub: true,
	allowed: undefined,
	allows: () => true
}
const NOTHING: HubPicks = { hub: false, allowed: '{}', allows: () => false }

/**
 * The Hub scripts a picker offers, as `check_can_name_runnables` decides when the path is saved.
 * A script the Hub does not flag read-only reads as one that can write, so a picker may offer
 * less than the server allows, never more.
 */
export function hubPicks(caps: RoleCapabilities, hub: RoleHub | undefined): HubPicks {
	if (caps.code) return EVERYTHING
	const list = hubAllowance(caps, hub)
	const granted = Object.entries(list).filter(([, v]) => v !== 'none')
	if (granted.length === 0) return NOTHING
	if (Object.keys(list).length === 1 && list[HUB_DEFAULT_KEY] === 'write') return EVERYTHING
	return {
		hub: true,
		allowed: JSON.stringify(list),
		allows: (app, readOnly) => {
			const level = hubLevel(list, app.toLowerCase())
			return level === 'write' || (level === 'read' && readOnly === true)
		}
	}
}

/**
 * `allowed` in whichever form is shorter: as set, or `*` at write with the level of every other
 * integration in `names`, the Hub's lowercased. A role pinning hundreds of integrations otherwise
 * passes a common proxy's 8 KB URL limit. An integration `names` lacks gets write in the second
 * form, which `allows` filters out again, so a stale `names` costs only places in a capped list.
 */
export function shorterAllowed(allowed: string, names: string[]): string {
	const list = JSON.parse(allowed)
	const inverted: Record<string, string> = { [HUB_DEFAULT_KEY]: 'write' }
	for (const n of names) {
		const level = hubLevel(list, n)
		// The server refuses a key with `/` or an empty one.
		if (level !== 'write' && n && !n.includes('/')) inverted[n] = level
	}
	const other = JSON.stringify(inverted)
	return other.length < allowed.length ? other : allowed
}

/** `allowed` as a picker sends it, or as set when the Hub's names fail to load. Pickers still
 *  filter the results with `allows`: a Hub or search index may predate the filter, and an
 *  inverted list's `*` admits an integration added since the names were read. */
export async function sentAllowed(allowed: string | undefined): Promise<string | undefined> {
	return (
		allowed &&
		listHubIntegrationNames().then(
			(names) => shorterAllowed(allowed, names),
			() => allowed
		)
	)
}

/** `hubPicks` in `workspace`, read once: for code acting on an explicit workspace, such as the
 *  AI chat's tools. */
export function hubPicksIn(workspace: string): HubPicks {
	return hubPicks(
		capabilitiesInWorkspace(workspace),
		get(userWorkspaces).find((w) => w.id === workspace)?.hub
	)
}

/** `hubPicks` for the user acting in the operating workspace, from the workspace list its
 *  capabilities come from, so both refresh together. Nothing when the instance disables the
 *  Hub: the Hub pickers then render nothing, so a view gated on `hub` must fall back to its
 *  workspace picker. Reads context: call during component initialisation. */
export function useHubPicks(): Readable<HubPicks> {
	return derived(
		[useRoleCapabilities(), useOperatingWorkspace(), userWorkspaces, disableHubStore],
		([caps, ws, workspaces, disabled]) =>
			disabled ? NOTHING : hubPicks(caps, workspaces.find((w) => w.id === ws)?.hub)
	)
}
