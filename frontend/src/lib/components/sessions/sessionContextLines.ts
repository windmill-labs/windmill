import { BookOpen, Folder, Paperclip, Plug, ScrollText, Wrench } from 'lucide-svelte'
import type { AIChatManager } from '$lib/components/copilot/chat/AIChatManager.svelte'

/** One line of the session panel's Context section: a kind of thing the assistant works
 * with, and how many of it are on. */
export type SessionContextLine = {
	label: string
	icon: typeof Folder
	/** The assistant settings section that lists the line in full. */
	section?: 'tools' | 'skills' | 'instructions' | 'mcp' | 'files'
	/** The working folders, which the settings do not hold: the line opens the composer's
	 * folder picker instead. */
	workingIn?: true
	/** How many are on; the working folders say "All" or "None" while no folder is chosen. */
	value: string
	/** Every name, for the tooltip. */
	names: string[]
}

const lastSegment = (p: string) => p.slice(p.lastIndexOf('/') + 1)

/**
 * What the assistant works with in the session, a line per kind: where it works, then the
 * assistant settings' sections in their order, with their icons and labels, so a line reads
 * as the section it opens. Every line is always there, so the section keeps its shape.
 */
export function sessionContextLines(manager: AIChatManager): SessionContextLine[] {
	const scope = manager.workingScope
	const roots = scope?.roots
	const custom = manager.customInstructions
	const instructionFolders = new Set(
		manager.folderInstructions.map((i) => i.scope.replace(/\/$/, ''))
	)
	const files = manager.attachedFiles
	const counted = (
		kind: Omit<SessionContextLine, 'value' | 'names'>,
		names: string[]
	): SessionContextLine => ({ ...kind, value: String(names.length), names })
	return [
		{
			label: 'Folders',
			icon: Folder,
			workingIn: true,
			value: roots?.length ? String(roots.length) : roots ? 'None' : 'All',
			names: [...(roots ?? [])]
		},
		{
			label: 'Tools',
			icon: Wrench,
			section: 'tools',
			value: String(manager.availableTools.length + manager.providerTools.length),
			names: []
		},
		// The working folders suspend the skills saved in other folders.
		counted(
			{ label: 'Skills', icon: BookOpen, section: 'skills' },
			manager.globalSkills.filter((s) => !scope || scope.loadsSkill(s.path)).map((s) => s.name)
		),
		// The workspace's and the user's own, named as the settings name them, then the folders.
		counted({ label: 'Instructions', icon: ScrollText, section: 'instructions' }, [
			...(custom.workspace ? ['Workspace'] : []),
			...(custom.user ? ['You'] : []),
			...[...instructionFolders].map(lastSegment)
		]),
		counted(
			{ label: 'MCP connections', icon: Plug, section: 'mcp' },
			manager.mcpServers.map((s) => lastSegment(s.path))
		),
		// Files dropped on a message included: the assistant reads them as it does the others.
		counted(
			{ label: 'Files & folders', icon: Paperclip, section: 'files' },
			[...files.folders, ...files.standalone, ...files.messageAttached].map((f) => f.name)
		)
	]
}
