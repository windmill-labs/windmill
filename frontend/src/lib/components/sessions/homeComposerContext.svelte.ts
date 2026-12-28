import type { ContextElement } from '$lib/components/copilot/chat/context'
import { asAppIcon } from '$lib/components/apps/appIcon'
import type { BulkKind } from '$lib/components/home/homeSelection.svelte'
import type { ScopeResources } from '$lib/components/copilot/chat/workingScope'
import type { ComposerSelection } from '$lib/components/copilot/chat/composerBox'

/** Resolves once the element is in the draft, so several attach in the order given. */
type Attach = (element: ContextElement) => Promise<void>

/** What the composer can take as context from a workspace item: a script, a flow, a code app
 * or an agent, as "+" → Mention file builds it. A visual-builder app has no context element,
 * so it gets none. */
export function itemContextElement(item: {
	kind: BulkKind
	path: string
	summary?: string
	rawApp?: boolean
	icon?: unknown
}): ContextElement | undefined {
	const type =
		item.kind === 'script'
			? 'workspace_script'
			: item.kind === 'flow'
				? 'workspace_flow'
				: item.kind === 'app' && item.rawApp
					? 'workspace_app'
					: item.kind === 'agent'
						? 'workspace_agent'
						: undefined
	if (!type) return undefined
	const element = { path: item.path, title: item.path, summary: item.summary, deletable: true }
	return type === 'workspace_app'
		? { type, ...element, icon: asAppIcon(item.icon) }
		: { type, ...element }
}

/** The chat behind Home's composer, once loaded. */
export type HomeChat = {
	attach: Attach
	attachFiles: (files: File[]) => Promise<void>
	focus: (selection?: ComposerSelection) => void
	/** The box's accent outline, for a composer the user is sent to without it moving. */
	flash: () => void | Promise<void>
	/** Text put before the draft, for an entry point that comes with a question. */
	prefill: (text: string) => void | Promise<void>
	/** Assistant settings on `section`, focused on `root`'s folder. */
	openSettings: (section: 'instructions' | 'skills' | 'mcp', root: string) => void | Promise<void>
	/** What the assistant loads in the draft's workspace, undefined while unknown. */
	readonly scopeResources: ScopeResources | undefined
}

/** The same, from a composer that loads the chat first where an action needs it. */
type Registration = Omit<HomeChat, 'focus' | 'attachFiles'> & {
	/** The draft the composer shows. */
	sessionId: string
	focus: () => void
}

let registered = $state.raw<Registration | undefined>(undefined)

/**
 * The way from anywhere on Home into Home's composer: a row's "Ask AI" hands its item over
 * here, and the composer takes it as context. Only a mounted composer registers, so a page
 * whose composer is removed, hidden or not Home offers no button that would go nowhere.
 */
export const homeComposerContext = {
	get available(): boolean {
		return registered !== undefined
	},
	/** The instructions, skills and MCP servers the tree's folder badges count. */
	get scopeResources(): ScopeResources | undefined {
		return registered?.scopeResources
	},
	async attach(element: ContextElement): Promise<void> {
		await registered?.attach(element)
	},
	/** Whether Home's composer is on screen with this draft. */
	holds(sessionId: string): boolean {
		return registered?.sessionId === sessionId
	},
	focus(): void {
		registered?.focus()
	},
	flash(): void {
		void registered?.flash()
	},
	prefill(text: string): void {
		void registered?.prefill(text)
	},
	openSettings(section: 'instructions' | 'skills' | 'mcp', root: string): void {
		void registered?.openSettings(section, root)
	},
	/** Returns the unregister, which only clears its own registration: a remount registers
	 * the new composer before the old one is destroyed. */
	register(registration: Registration): () => void {
		registered = registration
		return () => {
			if (registered === registration) registered = undefined
		}
	}
}
