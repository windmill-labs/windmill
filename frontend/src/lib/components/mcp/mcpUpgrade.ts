import type { TruncatedToken } from '$lib/gen'
import { MCP_SESSION, RUNNABLES_AS_TOOLS } from './McpAccessPicker.svelte'

const RECENT_MS = 30 * 24 * 60 * 60 * 1000

/** Scopes that already decide the toolset of an `mcp:all` token. */
const DECIDED = [MCP_SESSION, RUNNABLES_AS_TOOLS, 'mcp:read_only', 'mcp:read_run']

/** Whether adding `mcp:session` moves this token from the endpoint tools to the session toolset
 *  without losing anything else: the session toolset has no hub scripts as tools, and refuses a
 *  token carrying a non-MCP scope (`admits` in backend/windmill-mcp/src/server/session.rs). */
export function canUpgradeMcpScopes(scopes: string[]): boolean {
	return (
		scopes.includes('mcp:all') &&
		scopes.every(
			(s) =>
				(s.startsWith('mcp:') && !s.startsWith('mcp:hub:') && !DECIDED.includes(s)) ||
				s.startsWith('if_jobs:filter_tags:')
		)
	)
}

/** Recently used tokens the upgrade applies to. */
export function upgradableMcpTokens(tokens: TruncatedToken[], now = Date.now()): TruncatedToken[] {
	return tokens.filter(
		(t) =>
			canUpgradeMcpScopes(t.scopes ?? []) &&
			now - Date.parse(t.last_used_at) < RECENT_MS &&
			(!t.expiration || Date.parse(t.expiration) > now)
	)
}
