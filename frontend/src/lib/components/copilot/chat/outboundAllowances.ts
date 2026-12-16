import { get } from 'svelte/store'
import { userStore } from '$lib/stores'
import { recordedMcpConsent } from '$lib/components/mcp/enabledServers'

/**
 * Outside parties (`OutboundTarget` keys) a user allowed for every chat in a workspace, per
 * account. A host is kept by name. An MCP server is kept with the connection the user turned it
 * on with, so the allowance lapses when that connection changes or the server is turned off:
 * re-allowing a different address or token is the user's call, not this record's.
 */
const STORAGE_KEY = 'wm_ai_outbound_allowed'
const HOST = 'host'

function scope(workspace: string): string | undefined {
	const email = get(userStore)?.email
	return workspace && email ? `${workspace}:${email}` : undefined
}

function readAll(): Record<string, Record<string, string>> {
	if (typeof localStorage === 'undefined') return {}
	try {
		const parsed = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '{}')
		return parsed && typeof parsed === 'object' ? parsed : {}
	} catch {
		return {}
	}
}

function writeScope(workspace: string, update: (current: Record<string, string>) => void): boolean {
	const s = scope(workspace)
	if (!s || typeof localStorage === 'undefined') return false
	const all = readAll()
	const current = { ...(all[s] ?? {}) }
	update(current)
	all[s] = current
	try {
		localStorage.setItem(STORAGE_KEY, JSON.stringify(all))
		return true
	} catch (e) {
		console.error(`Failed to persist ${STORAGE_KEY}`, e)
		return false
	}
}

function mcpPath(key: string): string | undefined {
	return key.startsWith('mcp:') ? key.slice('mcp:'.length) : undefined
}

/** What an allowance for `key` must match: the server's recorded connection, or the host marker. */
function expected(workspace: string, key: string): string | undefined {
	const path = mcpPath(key)
	if (path !== undefined) return recordedMcpConsent(workspace, path)
	return key.startsWith('web:') ? HOST : undefined
}

/** False when nothing could be recorded: no account, or an MCP server with no recorded connection. */
export function allowTargetInWorkspace(workspace: string, key: string): boolean {
	const value = expected(workspace, key)
	if (value === undefined) return false
	return writeScope(workspace, (current) => {
		current[key] = value
	})
}

export function targetAllowedInWorkspace(workspace: string | undefined, key: string): boolean {
	if (!workspace) return false
	const s = scope(workspace)
	if (!s) return false
	const stored = readAll()[s]?.[key]
	return stored !== undefined && stored === expected(workspace, key)
}

/** The allowances that still hold, for the settings list. */
export function workspaceAllowedTargets(workspace: string): string[] {
	const s = scope(workspace)
	if (!s) return []
	return Object.keys(readAll()[s] ?? {})
		.filter((key) => targetAllowedInWorkspace(workspace, key))
		.sort()
}

export function forgetTargetInWorkspace(workspace: string, key: string) {
	writeScope(workspace, (current) => {
		delete current[key]
	})
}
