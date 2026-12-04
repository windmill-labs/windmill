import type { AIProvider } from '$lib/gen'

/**
 * What a "Workspace | AI resource" picker shows, as opposed to what it has picked. Only picking a
 * model writes the provider: the switch and a resource pick just browse, so looking at the other
 * side never swaps the model a step or a chat runs on behind the user's back.
 */
export class SourceBrowsing {
	#side = $state<'workspace' | 'resource' | undefined>(undefined)
	/** A resource being looked at, whose models are listed until one is picked. */
	resource = $state<{ path: string; provider: AIProvider } | undefined>(undefined)

	constructor(private readonly onWorkspace: () => boolean) {}

	/** The side shown: the one browsed, else the one the provider is on. */
	get showsWorkspace(): boolean {
		return this.#side ? this.#side === 'workspace' : this.onWorkspace()
	}

	show(workspace: boolean) {
		this.#side = workspace === this.onWorkspace() ? undefined : workspace ? 'workspace' : 'resource'
	}

	browseResource(path: string, provider: AIProvider) {
		this.resource = { path, provider }
		this.show(false)
	}

	/** Back to what is picked: after a pick, or when the picker closes. */
	stop() {
		this.#side = undefined
		this.resource = undefined
	}
}
