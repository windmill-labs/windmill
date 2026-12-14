import { get } from 'svelte/store'
import { userStore } from '$lib/stores'
import { hash } from '$lib/components/apps/editor/commonAppUtils'
import { createPathsPreference } from '$lib/components/copilot/chat/enabledPathsPreference'

/** Which MCP servers the chat may act through, per workspace and per account. A
 * server's tools both reach an external system and put their descriptions in the
 * model's context, so one is off until it is turned on; connecting one through the
 * chat turns it on for the person who connected it. */
const preference = createPathsPreference('wm_mcp_enabled', false)

/** Servers are off by default, so what is stored as on is the whole enabled set. */
export const enabledMcpPaths = preference.explicitlyEnabledPaths
export const isMcpEnabled = preference.isEnabled

/** Every decision drops the recorded connection: the next load records what the server is then. */
export function setMcpEnabled(workspace: string, path: string, enabled: boolean): boolean {
	writeConsent(workspace, path, undefined)
	return preference.setEnabled(workspace, path, enabled)
}

/**
 * Turning a server on is consent to the address and credentials it had then, not to whatever a
 * writer of that path puts there later: the chat reads the token and headers as the user and sends
 * them to the resource's URL. So each enabled path records a hash of those fields, and a server
 * whose fields changed is turned off until the user turns it on again.
 */
const CONSENT_KEY = 'wm_mcp_consent'

export async function mcpConnectionFingerprint(value: unknown): Promise<string> {
	const v = (value ?? {}) as Record<string, unknown>
	const headers = v.headers && typeof v.headers === 'object' ? v.headers : {}
	const sortedHeaders = Object.fromEntries(
		Object.entries(headers as Record<string, unknown>).sort(([a], [b]) => a.localeCompare(b))
	)
	return hash(JSON.stringify([v.url ?? null, v.token ?? null, sortedHeaders]))
}

/** `agent`: servers picked as an agent's MCP input, kept apart from the chat's so that neither
 * decision turns on, or drops, the other. */
function consentScope(workspace: string, kind: 'chat' | 'agent' = 'chat'): string | undefined {
	const email = get(userStore)?.email
	if (!email) return undefined
	return kind === 'chat' ? `${workspace}:${email}` : `${workspace}:${email}:agent`
}

function readConsent(): Record<string, Record<string, string>> {
	if (typeof localStorage === 'undefined') return {}
	try {
		return JSON.parse(localStorage.getItem(CONSENT_KEY) ?? '{}')
	} catch {
		return {}
	}
}

function writeConsent(
	workspace: string,
	path: string,
	fingerprint: string | undefined,
	kind: 'chat' | 'agent' = 'chat'
) {
	const scope = consentScope(workspace, kind)
	if (!scope || typeof localStorage === 'undefined') return
	const all = readConsent()
	const current = { ...(all[scope] ?? {}) }
	if (fingerprint === undefined) delete current[path]
	else current[path] = fingerprint
	all[scope] = current
	try {
		localStorage.setItem(CONSENT_KEY, JSON.stringify(all))
	} catch (e) {
		console.error(`Failed to persist ${CONSENT_KEY}`, e)
	}
}

/** Whether an enabled server still has the connection it was turned on with. The first check
 * after turning it on records the connection. A changed one is turned off. */
export function checkMcpConsent(workspace: string, path: string, fingerprint: string): boolean {
	const scope = consentScope(workspace)
	if (!scope) return false
	const recorded = readConsent()[scope]?.[path]
	if (recorded === undefined) {
		writeConsent(workspace, path, fingerprint)
		return true
	}
	if (recorded === fingerprint) return true
	setMcpEnabled(workspace, path, false)
	return false
}

/** The connection the user turned an enabled server on with, once the chat has recorded it. */
export function recordedMcpConsent(workspace: string, path: string): string | undefined {
	const scope = consentScope(workspace)
	return scope ? readConsent()[scope]?.[path] : undefined
}

/** Picking a server for an agent's MCP input is consent to its connection as it is now: the run
 * resolves its token and headers as the person running it and sends them to its URL. */
export function recordAgentMcpConsent(workspace: string, path: string, fingerprint: string) {
	writeConsent(workspace, path, fingerprint, 'agent')
}

/** Whether a picked server still has the connection it was picked with; `undefined` when nothing
 * was recorded for it (a pick made before picks were recorded). */
export function agentMcpConsentHolds(
	workspace: string,
	path: string,
	fingerprint: string
): boolean | undefined {
	const scope = consentScope(workspace, 'agent')
	if (!scope) return false
	const recorded = readConsent()[scope]?.[path]
	return recorded === undefined ? undefined : recorded === fingerprint
}
