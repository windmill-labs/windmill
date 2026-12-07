import { derived, type Readable } from 'svelte/store'
import type { RoleCapabilities, RoleHub } from '$lib/gen'
import { hubAllowance } from '$lib/workspaceRoles'
import { useRoleCapabilities } from '$lib/operatorWriteRights'
import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
import { userWorkspaces } from '$lib/stores'

export type HubPicks = {
	/** Whether the user gets the Hub at all. */
	hub: boolean
	/** For a role `allows` restricts, its setting as the Hub script endpoints' `allowed`
	 *  parameter, which filters before their limit and score cut. */
	allowed: string | undefined
	/** Whether the user may pick a Hub script of integration `app`. An integration's chip asks
	 *  with `readOnly` true: the role can use it if it allows any of its scripts. */
	allows: (app: string, readOnly: boolean | undefined) => boolean
}

const EVERYTHING: HubPicks = { hub: true, allowed: undefined, allows: () => true }
const NOTHING: HubPicks = { hub: false, allowed: '{}', allows: () => false }

/**
 * The Hub scripts a picker offers, as `check_can_name_runnables` decides when the path is saved.
 * A script the Hub does not flag read-only reads as one that can write, so a picker may offer
 * less than the server allows, never more.
 */
export function hubPicks(caps: RoleCapabilities, hub: RoleHub | undefined): HubPicks {
	if (caps.code) return EVERYTHING
	const allowance = hubAllowance(caps, hub)
	if (allowance === null) return EVERYTHING
	const levels = new Map(Object.entries(allowance).map(([k, v]) => [k.toLowerCase(), v]))
	if (levels.size === 0) return NOTHING
	return {
		hub: true,
		allowed: JSON.stringify(Object.fromEntries(levels)),
		allows: (app, readOnly) => {
			const level = levels.get(app.toLowerCase())
			return level === 'write' || (level === 'read' && readOnly === true)
		}
	}
}

/** `hubPicks` for the user acting in the operating workspace, from the workspace list its
 *  capabilities come from, so both refresh together. Reads context: call during component
 *  initialisation. */
export function useHubPicks(): Readable<HubPicks> {
	return derived(
		[useRoleCapabilities(), useOperatingWorkspace(), userWorkspaces],
		([caps, ws, workspaces]) => hubPicks(caps, workspaces.find((w) => w.id === ws)?.hub)
	)
}
