import { sendUserToast } from '$lib/toast'
import { checkMcpConsent, enabledMcpPaths, mcpConnectionFingerprint } from './enabledServers'
import { listVisibleMcpServers } from './ownServers'

export type McpServer = { path: string; editedAt?: string }

/**
 * The `mcp` resources the user turned on for this workspace. Readable is not
 * enough: a shared resource would otherwise put a server the user never chose
 * into every one of their sessions.
 */
export async function loadMcpServers(workspace: string): Promise<McpServer[]> {
	if (!workspace) return []
	// The enabled set is local, so a workspace with nothing turned on is settled
	// without a request — this runs before every send.
	const enabled = enabledMcpPaths(workspace)
	if (enabled.length === 0) return []
	try {
		const servers = (await listVisibleMcpServers(workspace)).filter((s) => enabled.includes(s.path))
		const kept: McpServer[] = []
		for (const s of servers) {
			if (checkMcpConsent(workspace, s.path, await mcpConnectionFingerprint(s.value))) {
				kept.push({ path: s.path, editedAt: s.editedAt })
			} else {
				sendUserToast(
					`The MCP server ${s.path} changed its address or credentials since you turned it on. Turn it on again to use it.`,
					true
				)
			}
		}
		return kept
	} catch (e) {
		console.error('Failed to load MCP servers', e)
		return []
	}
}
