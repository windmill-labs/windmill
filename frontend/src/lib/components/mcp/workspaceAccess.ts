import { encodePathParam } from '$lib/apiPathParams'
import { apiBaseUrl } from '$lib/apiBaseUrl.svelte'
import type { McpWorkspaceAccess } from '$lib/gen'
import type { McpAccess } from './McpAccessPicker.svelte'
import type { ToolsetLevel } from './toolsets.svelte'

export type WorkspaceAccess = McpWorkspaceAccess['access']

/** What each access level lets the client do. */
export const ACCESS_HINTS: Record<McpAccess, string> = {
	full: 'Explore, build, test, deploy and run, as far as your role allows.',
	read_run:
		'Explore, and run deployed scripts, flows and agents, without building or deploying anything.',
	read: 'Explore and read. Nothing is run or changed.',
	selected: 'The scripts and flows you pick, each as its own tool. To share a few automations.'
}

const LABELS: Record<WorkspaceAccess, string> = {
	build_and_run: 'Everything your role allows',
	run_and_edit: 'Everything your role allows',
	read_and_run: 'Read and run',
	read_only: 'Read only',
	runnables: 'Scripts and flows as tools',
	off: 'Not available'
}

/** Whether a connection with the `picked` access gets anything in a workspace: tools run, so a
 *  read-only pick leaves nothing of a role's tools, and a read-only role nothing of a selection. */
export function givesAnything(workspace: McpWorkspaceAccess, picked: McpAccess): boolean {
	const { access } = workspace
	return !(
		access === 'off' ||
		(picked === 'read' && access === 'runnables') ||
		(picked === 'selected' && access === 'read_only')
	)
}

/** What a connection with the `picked` access gets in a workspace. */
export function accessLabel(workspace: McpWorkspaceAccess, picked: McpAccess): string {
	const { access, runnables } = workspace
	if (!givesAnything(workspace, picked)) return LABELS.off
	if (picked === 'read') return LABELS.read_only
	if (picked === 'selected') {
		return access === 'runnables'
			? 'The ones you select among those your role offers'
			: 'The scripts and flows you select'
	}
	if (access === 'runnables') {
		if (runnables === undefined) return LABELS.runnables
		return `${runnables} ${runnables === 1 ? 'script or flow' : 'scripts and flows'} as tools`
	}
	if (picked === 'read_run' && access !== 'read_only') return LABELS.read_and_run
	return LABELS[access]
}

/** Whether build and run holds back something in a workspace all the same, keeping the label
 *  of the level picked: a role writing no scripts, flows or apps, or only some kinds, or deploy
 *  rules blocking the user. */
export function restricted(workspace: McpWorkspaceAccess, picked: McpAccess): boolean {
	return (
		picked === 'full' &&
		(workspace.access === 'run_and_edit' ||
			(workspace.access === 'build_and_run' && workspace.restricted))
	)
}

/** The covered workspaces a connection serves. One set to scripts and flows as tools is served
 *  only to a connection covering it alone. */
export function servedOn(
	covered: McpWorkspaceAccess[],
	all: boolean,
	picked: McpAccess
): McpWorkspaceAccess[] {
	const alone = !all && covered.length === 1
	return covered.filter((w) => w.access !== 'runnables' || alone)
}

/** The session toolset a connection with the `picked` access gets in a workspace, none where it
 *  gets scripts and flows as tools or nothing. */
export function toolsetLevel(
	workspace: McpWorkspaceAccess,
	picked: McpAccess
): ToolsetLevel | undefined {
	const { access } = workspace
	if (access === 'runnables' || access === 'off' || picked === 'selected') return undefined
	if (picked === 'read' || access === 'read_only') return 'read'
	// A role that edits a few kinds is served the full toolset, held to those kinds.
	if (picked === 'read_run' || access === 'read_and_run') return 'read_run'
	return 'full'
}

export const RANK: Record<ToolsetLevel, number> = { read: 0, read_run: 1, full: 2 }
const LEVEL_LABELS: Record<ToolsetLevel, string> = {
	full: LABELS.build_and_run,
	read_run: LABELS.read_and_run,
	read: LABELS.read_only
}

/** The one access a connection is shown: the highest level a served workspace gives, and whether
 *  another gives less. Which one gives less is not named, its role refusing per call. */
export function connectionLevel(
	served: McpWorkspaceAccess[],
	picked: McpAccess
): { level?: ToolsetLevel; label: string; hint: string; less: boolean } {
	const levels = served.map((w) => toolsetLevel(w, picked))
	const level = levels.reduce<ToolsetLevel | undefined>(
		(top, l) => (l && (!top || RANK[l] > RANK[top]) ? l : top),
		undefined
	)
	if (!level) {
		// Nothing of the session toolset: a selection, scripts and flows as tools, or nothing.
		const first = served[0]
		return {
			label: first ? accessLabel(first, picked) : LABELS.off,
			hint: first ? accessHint(first, picked) : '',
			less: false
		}
	}
	const less = served.some((w, i) => levels[i] !== level || restricted(w, picked))
	return { level, label: LEVEL_LABELS[level], hint: ACCESS_HINTS[level], less }
}

/** The MCP URL connecting to this workspace alone. */
export function workspaceMcpUrl(id: string): string {
	return `${apiBaseUrl('mcp')}/api/mcp/w/${encodePathParam('workspace', id ?? '')}/mcp`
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

/** What a level means in a workspace. */
export function accessHint(workspace: McpWorkspaceAccess, picked: McpAccess): string {
	const level = toolsetLevel(workspace, picked)
	return !givesAnything(workspace, picked)
		? 'Nothing the client can use there with this access.'
		: workspace.access === 'runnables'
			? 'The scripts and flows your role offers, each as its own tool.'
			: ACCESS_HINTS[level ?? picked]
}

/** Whether a workspace gives less than, or other than, the `picked` access. */
export function narrows(workspace: McpWorkspaceAccess, picked: McpAccess): boolean {
	if (!givesAnything(workspace, picked) || restricted(workspace, picked)) return true
	if (picked === 'read' || picked === 'selected') return false
	return workspace.access === 'runnables' || toolsetLevel(workspace, picked) !== picked
}
