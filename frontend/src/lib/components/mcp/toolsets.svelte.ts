import { SvelteMap } from 'svelte/reactivity'

export type ToolsetEntry = {
	name: string
	description: string
	/** The JSON Schema of its arguments. */
	parameters?: Record<string, any>
}
export type ToolsetLevel = 'read' | 'read_run' | 'full'

const toolsets = new SvelteMap<ToolsetLevel, ToolsetEntry[]>()
const loading = new Set<ToolsetLevel>()

/** The tools the server lists for an access level, undefined until loaded. The first read
 *  starts the load. */
export function toolset(level: ToolsetLevel): ToolsetEntry[] | undefined {
	if (!toolsets.has(level) && !loading.has(level)) {
		loading.add(level)
		fetch(`/api/mcp/toolset?access=${level}`)
			.then((r) => (r.ok ? r.json() : []))
			.then((tools: ToolsetEntry[]) => toolsets.set(level, tools))
			.catch(() => toolsets.set(level, []))
			.finally(() => loading.delete(level))
	}
	return toolsets.get(level)
}
