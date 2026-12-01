import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
import type { McpWorkspaceAccess } from '$lib/gen'
import type { McpAccess } from './McpAccessPicker.svelte'

export type WorkspaceAccess = McpWorkspaceAccess['access']

const LABELS: Record<WorkspaceAccess, string> = {
	build_and_run: 'Build and run',
	run_and_edit: 'Read and run',
	read_and_run: 'Read and run',
	read_only: 'Read only',
	runnables: 'Scripts and flows as tools',
	off: 'Not available'
}

/** What a connection with the `picked` access gets in a workspace. */
export function accessLabel(workspace: McpWorkspaceAccess, picked: McpAccess): string {
	const { access, runnables } = workspace
	if (access === 'off') return LABELS.off
	if (picked === 'read') return access === 'runnables' ? LABELS.off : LABELS.read_only
	// Without runs, a selection of scripts and flows leaves nothing.
	if (picked === 'selected') {
		if (access === 'read_only') return LABELS.off
		return access === 'runnables'
			? 'The ones you select among those your role offers'
			: 'The scripts and flows you select'
	}
	if (access === 'runnables') {
		if (runnables === undefined) return LABELS.runnables
		return `${runnables} ${runnables === 1 ? 'script or flow' : 'scripts and flows'} as tools`
	}
	if (picked === 'read_run' && access !== 'read_only') return LABELS.read_and_run
	if (access === 'run_and_edit') {
		const edits = workspace.edits ?? []
		const last = edits.at(-1)
		const listed = edits.length > 1 ? `${edits.slice(0, -1).join(', ')} and ${last}` : last
		return listed ? `${LABELS.run_and_edit}, edit ${listed}` : LABELS.run_and_edit
	}
	return LABELS[access]
}

/** Whether roles set the access in every workspace covered, which leaves nothing to choose. */
export function accessIsSet(covered: McpWorkspaceAccess[]): boolean {
	return covered.length > 0 && covered.every((w) => w.limited)
}

/** The MCP URL connecting to this workspace alone. */
export function workspaceMcpUrl(id: string): string {
	return `${apiBaseUrl('mcp')}/api/mcp/w/${id}/mcp`
}

export type ConnectionDefault = {
	/** Every workspace, those joined later included. */
	all: boolean
	picked: string[]
	/** Each workspace needs a connection of its own, so one is preselected. */
	oneEach: boolean
}

/** The workspaces a connection on the global URL covers by default. Scripts and flows as tools
 *  are served to a connection covering that workspace alone, so where a user has nothing else,
 *  one workspace is preselected: all of them would leave the client without a tool. */
export function defaultConnection(workspaces: McpWorkspaceAccess[]): ConnectionDefault {
	const asTools = workspaces.filter((w) => w.access === 'runnables')
	const session = workspaces.some((w) => w.access !== 'runnables' && w.access !== 'off')
	if (session || asTools.length === 0) return { all: true, picked: [], oneEach: false }
	const first = asTools.find((w) => w.runnables) ?? asTools[0]
	return { all: false, picked: [first.id], oneEach: asTools.length > 1 }
}

/** Whether `workspace`, set to tools, needs its own connection next to the `covered` ones. A
 *  read-only connection runs nothing there either way. */
export function connectsSeparately(
	workspace: McpWorkspaceAccess,
	all: boolean,
	covered: string[],
	picked: McpAccess
) {
	return workspace.access === 'runnables' && picked !== 'read' && (all || covered.length > 1)
}
