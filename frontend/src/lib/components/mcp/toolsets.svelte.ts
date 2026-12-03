import { SvelteMap } from 'svelte/reactivity'

export type ToolsetEntry = {
	name: string
	description: string
	/** The JSON Schema of its arguments. */
	parameters?: Record<string, any>
}
export type ToolsetLevel = 'read' | 'read_run' | 'full'

const toolsets = new SvelteMap<string, ToolsetEntry[]>()
const loading = new Set<string>()

function load(url: string): ToolsetEntry[] | undefined {
	if (!toolsets.has(url) && !loading.has(url)) {
		loading.add(url)
		fetch(url)
			.then((r) => (r.ok ? r.json() : []))
			.then((tools: ToolsetEntry[]) => toolsets.set(url, tools))
			.catch(() => toolsets.set(url, []))
			.finally(() => loading.delete(url))
	}
	return toolsets.get(url)
}

/** The tools the server lists for an access level, undefined until loaded. The first read
 *  starts the load. */
export function toolset(level: ToolsetLevel): ToolsetEntry[] | undefined {
	return load(`/api/mcp/toolset?access=${level}`)
}

/** The scripts and flows a connection to `workspace` lists where the caller's role offers them
 *  as tools; with `superAdmin`, one carrying the caller's superadmin rights. */
export function runnableToolset(
	workspace: string,
	superAdmin = false
): ToolsetEntry[] | undefined {
	return load(
		`/api/mcp/gateway/oauth/server/runnable_tools?workspace_id=${encodeURIComponent(workspace)}&super_admin=${superAdmin}`
	)
}
