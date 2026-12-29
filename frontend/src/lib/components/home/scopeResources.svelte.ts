import { resource } from 'runed'
import type { ScopeResources } from '../copilot/chat/workingScope'
import { listFolderInstructions } from '../copilot/chat/folderInstructions'
import { isSkillEnabled } from '../copilot/chat/skills/enabledSkills'
import { listSkillResources } from '../copilot/chat/skills/skillResources'
import { loadMcpServers } from '../mcp/loadServers'

/** What the assistant would load in `workspace`, for the tree's folder badges while the chat,
 * which holds its own copy, is not loaded. */
export function useScopeResources(workspace: () => string | undefined) {
	return resource(workspace, async (ws, _prev, { signal }): Promise<ScopeResources | undefined> => {
		if (!ws) return undefined
		const listed = <T>(what: string, list: Promise<T[]>) =>
			list.catch((e) => {
				console.error(`Failed to load ${what}`, e)
				return [] as T[]
			})
		const [instructions, skills, mcpServers] = await Promise.all([
			listed('folder instructions', listFolderInstructions(ws)),
			listed(
				'AI skills',
				listSkillResources(ws).then((r) => r.skills.filter((s) => isSkillEnabled(ws, s.path)))
			),
			loadMcpServers(ws)
		])
		// The generated client can't take an abort signal, so drop a superseded response here.
		if (signal.aborted) throw new DOMException('superseded', 'AbortError')
		return { instructions, skills, mcpServers }
	})
}
