/**
 * MCP resources whose tools this browser has listed at the user's request.
 *
 * Listing tools connects to the URL the resource names and sends it the secrets the
 * resource references, resolved as the viewer. A step's resource path can come from a
 * flow the viewer did not write (a shared link's hash, a colleague's flow), so the tool
 * panel lists automatically only for a resource the viewer picked or listed before.
 */
const STORAGE_KEY = 'mcpToolsListedResources'
const MAX_ENTRIES = 500

function key(workspace: string, path: string): string {
	return `${workspace}:${path}`
}

function read(): string[] {
	try {
		const parsed = JSON.parse(localStorage.getItem(STORAGE_KEY) ?? '[]')
		return Array.isArray(parsed) ? parsed.filter((e) => typeof e === 'string') : []
	} catch {
		return []
	}
}

const sessionListed = new Set<string>()

export function hasListedMcpTools(workspace: string, path: string): boolean {
	const k = key(workspace, path)
	return sessionListed.has(k) || read().includes(k)
}

export function rememberListedMcpTools(workspace: string, path: string): void {
	const k = key(workspace, path)
	sessionListed.add(k)
	try {
		const entries = read().filter((e) => e !== k)
		entries.push(k)
		localStorage.setItem(STORAGE_KEY, JSON.stringify(entries.slice(-MAX_ENTRIES)))
	} catch {}
}
