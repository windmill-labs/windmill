import { BookOpen, Boxes, Folder, Paperclip, Plug, ScrollText } from 'lucide-svelte'
import type { AIChatManager } from '$lib/components/copilot/chat/AIChatManager.svelte'
import { pluralize } from '$lib/utils'

/** One name on a line. A workspace path is set in the code font. */
export type SessionContextName = { text: string; path?: boolean }

/** What a line stands for. The line shows the icon alone: the label names it in a tooltip
 * and to a screen reader. */
type SessionContextKind = {
	label: string
	icon: typeof Folder
	/** The assistant settings section that lists the line in full. The working folders have
	 * none: the composer sets them. */
	section?: 'tools' | 'skills' | 'instructions' | 'mcp' | 'files'
	/** Said in place of the names while nothing of the kind is on. A kind without it has no
	 * line then. */
	empty?: string
}

/** One line of the session panel's Context section: a kind of thing the assistant works
 * with, and which of them are on. */
export type SessionContextLine = SessionContextKind & {
	/** The first names. */
	names: SessionContextName[]
	/** How many more there are. */
	more: number
	/** Every name. */
	title: string
}

// A kind keeps the icon and the label it has where it is set: the composer's folder picker
// for the working folders, the assistant settings' own section for the others.
const WORKING_IN: SessionContextKind = { label: 'Working in', icon: Folder }
const TOOLS: SessionContextKind = { label: 'Tools', icon: Boxes, section: 'tools' }
const SKILLS: SessionContextKind = { label: 'Skills', icon: BookOpen, section: 'skills' }
const INSTRUCTIONS: SessionContextKind = {
	label: 'Instructions',
	icon: ScrollText,
	section: 'instructions'
}
// A connection is off until it is turned on in the settings, so the line stays while none
// is: it is the way there.
const MCP: SessionContextKind = {
	label: 'MCP connections',
	icon: Plug,
	section: 'mcp',
	empty: 'No MCP connections'
}
const FILES: SessionContextKind = { label: 'Files & folders', icon: Paperclip, section: 'files' }

const word = (text: string): SessionContextName => ({ text })
const path = (text: string): SessionContextName => ({ text, path: true })
const lastSegment = (p: string) => p.slice(p.lastIndexOf('/') + 1)

function line(
	kind: SessionContextKind,
	all: readonly SessionContextName[],
	shown: number
): SessionContextLine | undefined {
	if (all.length === 0 && kind.empty === undefined) return undefined
	return {
		...kind,
		names: all.slice(0, shown),
		more: Math.max(0, all.length - shown),
		title: all.map((n) => n.text).join(', ')
	}
}

/**
 * What the assistant works with in the session, a line per kind: where it works, then what
 * the assistant settings hold, in their order. Where it works always has its line, so the
 * Context section is never empty; any other kind has one while something of it is on, or
 * while it has words for nothing being on.
 */
export function sessionContextLines(manager: AIChatManager): SessionContextLine[] {
	const scope = manager.workingScope
	const roots = scope?.roots
	const tools = manager.availableTools.length + manager.providerTools.length
	const custom = manager.customInstructions
	const instructionFolders = new Set(
		manager.folderInstructions.map((i) => i.scope.replace(/\/$/, ''))
	)
	const files = manager.attachedFiles
	return [
		// A scope that names no folder reads as it does in the composer's picker.
		line(
			WORKING_IN,
			roots?.length ? roots.map(path) : [word(roots ? 'No folders' : 'All folders')],
			2
		),
		line(TOOLS, tools > 0 ? [word(pluralize(tools, 'tool'))] : [], 1),
		// The working folders suspend the skills saved in other folders.
		line(
			SKILLS,
			manager.globalSkills
				.filter((s) => !scope || scope.loadsSkill(s.path))
				.map((s) => word(s.name)),
			2
		),
		// The workspace's and the user's own, named as the settings name them, then the folders
		// by name: the settings list their paths.
		line(
			INSTRUCTIONS,
			[
				...(custom.workspace ? [word('Workspace')] : []),
				...(custom.user ? [word('You')] : []),
				...[...instructionFolders].map((f) => word(lastSegment(f)))
			],
			2
		),
		line(
			MCP,
			manager.mcpServers.map((s) => word(lastSegment(s.path))),
			3
		),
		// Files dropped on a message included: the assistant reads them as it does the others.
		line(
			FILES,
			[...files.folders, ...files.standalone, ...files.messageAttached].map((f) => word(f.name)),
			2
		)
	].filter((l) => l !== undefined)
}
