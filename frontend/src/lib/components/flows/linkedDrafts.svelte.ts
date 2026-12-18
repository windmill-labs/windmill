import { getContext, setContext } from 'svelte'
import { DraftService, type FlowValue } from '$lib/gen'
import { UserDraft } from '$lib/userDraft.svelte'

export type LinkedDraftKind = 'script' | 'agent'

const CONTEXT_KEY = 'LinkedDrafts'

/**
 * The scripts and agents a test run of this flow would take from the user's own drafts, as the
 * server decides it (`drafts/linked`), so a step's badge cannot disagree with what the run uses.
 */
export class LinkedDrafts {
	#keys = $state(new Set<string>())
	#seq = 0

	constructor(
		private readonly value: () => FlowValue | undefined,
		private readonly workspace: () => string | undefined
	) {}

	has(kind: LinkedDraftKind, path: string | undefined): boolean {
		return !!path && this.#keys.has(`${kind}:${path}`)
	}

	/** Delete the user's own draft, so test runs take the deployed version again. */
	async discard(kind: LinkedDraftKind, path: string): Promise<void> {
		const workspace = this.workspace()
		if (!workspace) return
		const itemKind = kind === 'agent' ? 'resource' : 'script'
		try {
			await DraftService.updateDraft({ workspace, kind: itemKind, path, requestBody: {} })
			// The row is gone; an editor cell in this tab would otherwise keep answering with it.
			UserDraft.forgetLocal(itemKind, path, { workspace })
		} finally {
			await this.refresh()
		}
	}

	async refresh(): Promise<void> {
		const value = this.value()
		const workspace = this.workspace()
		const seq = ++this.#seq
		if (!value || !workspace) {
			this.#keys = new Set()
			return
		}
		try {
			const linked = await DraftService.listLinkedDrafts({
				workspace,
				requestBody: { flow: { value: $state.snapshot(value) as FlowValue } }
			})
			if (seq === this.#seq) this.#keys = new Set(linked.map((d) => `${d.kind}:${d.path}`))
		} catch {
			// A badge is a hint: an outage leaves the last answer rather than failing the editor.
		}
	}
}

export function setLinkedDraftsContext(drafts: LinkedDrafts): void {
	setContext(CONTEXT_KEY, drafts)
}

export function getLinkedDraftsContext(): LinkedDrafts | undefined {
	return getContext<LinkedDrafts | undefined>(CONTEXT_KEY)
}

/** Every path a step of this flow names that could have a draft, as one string to react on: the
 *  linked set only changes when one of these does. */
export function linkedDraftCandidates(value: FlowValue | undefined): string {
	const out: string[] = []
	const visit = (node: unknown) => {
		if (Array.isArray(node)) return node.forEach(visit)
		if (!node || typeof node !== 'object') return
		const v = node as Record<string, unknown>
		// A pinned hash opts the step out, so pinning or unpinning has to refresh too.
		if (v.type === 'script' && typeof v.path === 'string')
			out.push(`script:${v.path}:${v.hash ?? ''}`)
		if (v.type === 'aiagent' && typeof v.agent === 'string') out.push(`agent:${v.agent}`)
		for (const child of Object.values(v)) visit(child)
	}
	visit(value)
	return out.sort().join('\n')
}
