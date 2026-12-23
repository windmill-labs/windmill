import { getContext, setContext, tick } from 'svelte'
import {
	AppService,
	DraftService,
	FlowService,
	ResourceService,
	ScriptService,
	type FlowModule,
	type FlowValue,
	type Script
} from '$lib/gen'
import { discardDraft, draftBaseIsStale } from '$lib/utils_draft_deploy'
import {
	fetchAgentWithDraft,
	isExpectedLinkFailure,
	linkedAgentPaths,
	settleAgentDraft,
	settleDraft,
	type LinkedAgentDraft
} from './linkedAgentDrafts'
import { forEachFlowModule } from './dfs'
import { markAgentWritten } from './agentEditorStore.svelte'
import { UserDraft } from '$lib/userDraft.svelte'
import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'

export type LinkedDraftKind = 'script' | 'agent'

const CONTEXT_KEY = 'LinkedDrafts'

/**
 * The scripts and agents a test run of this flow would take from the user's own drafts, as the
 * server decides it (`drafts/linked`), so a step's badge cannot disagree with what the run uses.
 */
export class LinkedDrafts {
	#keys = $state(new Set<string>())
	/** Bumped on each answer, for what reads a draft's content to read it again. */
	version = $state(0)
	#seq = 0

	constructor(
		private readonly value: () => FlowValue | undefined,
		private readonly workspace: () => string | undefined
	) {}

	/** The workspace the flow operates in, which may be a session's fork rather than the page's. */
	get workspaceId(): string | undefined {
		return this.workspace()
	}

	has(kind: LinkedDraftKind, path: string | undefined): boolean {
		return !!path && this.#keys.has(`${kind}:${path}`)
	}

	/** Delete the user's own draft, so test runs take the deployed version again. */
	async discard(kind: LinkedDraftKind, path: string): Promise<void> {
		const workspace = this.workspace()
		if (!workspace) return
		const itemKind = kind === 'agent' ? 'resource' : 'script'
		const result = await discardDraft(itemKind, path, workspace)
		// A mounted agent editor keeps its cell, which a test run prefers to the stored row.
		if (result.success) UserDraft.forgetLocal(itemKind, path, { workspace })
		await this.refresh()
		if (!result.success) throw new Error(result.error)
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
			if (seq === this.#seq) {
				this.#keys = new Set(linked.map((d) => `${d.kind}:${d.path}`))
				this.version++
			}
		} catch {
			// A badge is a hint: an outage leaves the last answer rather than failing the editor.
		}
	}
}

/** The workspace scripts a test of this flow runs from the user's draft. Asked only when a step
 *  could take one; a failure reads as none, as the badges do. */
export async function draftedScriptPaths(
	value: FlowValue,
	workspace: string | undefined
): Promise<Set<string>> {
	if (!workspace || !/^script:./m.test(linkedDraftCandidates(value))) return new Set()
	try {
		const linked = await DraftService.listLinkedDrafts({
			workspace,
			requestBody: { flow: { value: $state.snapshot(value) as FlowValue } }
		})
		return new Set(linked.filter((d) => d.kind === 'script').map((d) => d.path))
	} catch {
		return new Set()
	}
}

/** A workspace script a test of the flow takes from the user's draft, as the deploy dialog lists it. */
export interface LinkedScriptDraft {
	path: string
	/** Nothing is deployed at this path. */
	noDeployed: boolean
	/** The agents whose drafts are all that brings this script in, by a tool. Empty when the flow
	 *  uses it whatever happens to those drafts. */
	viaAgents: string[]
	/** A newer version was deployed after the draft began, which deploying it would revert. */
	stale: boolean
	/** Of the deployed script, to tell whether the user may write it. */
	extraPerms: Record<string, boolean>
	/** The path the draft gives it, when not the one it is at. Deploying moves the script there. */
	renamedTo?: string
	/** What else runs it at the path a rename takes away, but for what the deploy updates. */
	usedElsewhere: string[]
	/** The saved agents of the flow that have it as a tool, which a rename updates. */
	toolOf: ToolAgent[]
}

/** A saved agent whose tools a renamed script moves. */
export interface ToolAgent {
	path: string
	/** What is deployed of it has the script too, so the rename writes it. */
	deployed?: {
		extraPerms: Record<string, boolean>
		/** The identity it is set to run as. */
		runsAs?: string
	}
}

/** The flows, apps, scripts and saved agents that name the script at `path`, but for the flow at
 *  `flowPath`. */
async function otherUsers(path: string, workspace: string, flowPath?: string): Promise<string[]> {
	const query = { workspace, path, runnableKind: 'script' as const }
	const [flows, apps, scripts, agents] = await Promise.all([
		FlowService.listFlowPathsFromWorkspaceRunnable(query),
		AppService.listAppPathsFromWorkspaceRunnable(query),
		ScriptService.listScriptPathsFromWorkspaceRunnable({ workspace, path }),
		ResourceService.listResource({
			workspace,
			resourceType: 'ai_agent',
			perPage: 1000,
			value: JSON.stringify({ tools: [{ value: { type: 'script', path } }] })
		})
	])
	return [
		...new Set([
			...flows.filter((f) => f !== flowPath),
			...apps,
			...scripts,
			...agents.map((a) => a.path)
		])
	]
}

/** Point every step and inline agent tool that runs the latest version of `from` at `to`.
 *  Returns whether there was any. */
export function repointScript(value: FlowValue, from: string, to: string): boolean {
	const roots = [...(value.modules ?? []), value.failure_module, value.preprocessor_module]
	let moved = false
	forEachFlowModule(
		roots.filter((m) => m !== undefined && m !== null),
		({ value: v }) => {
			if (v.type === 'script' && v.path === from && !v.hash) {
				v.path = to
				moved = true
			}
		}
	)
	return moved
}

/** A copy of an agent's value with its tools moved from `from` to `to`, if it has any there. */
function repointedAgent<T>(agent: T, from: string, to: string): T | undefined {
	const next = $state.snapshot(agent) as T
	const modules = (next as { tools?: FlowModule[] } | undefined)?.tools ?? []
	return repointScript({ modules }, from, to) ? next : undefined
}

/**
 * Point the tools of the flow's saved agents at the new path of a script just moved: the user's
 * draft of each, and what is deployed, of which nothing else changes.
 */
export async function repointLinkedAgentTools(
	value: FlowValue,
	from: string,
	to: string,
	workspace: string
): Promise<void> {
	for (const path of linkedAgentPaths(value)) {
		try {
			// One the user cannot read is none of theirs to update.
			const agent = await fetchAgentWithDraft(path, workspace).catch((e) => {
				if (!isExpectedLinkFailure(e)) throw e
			})
			if (!agent) continue
			const { response, draft } = agent
			const { no_deployed, draft_saved_at } = response as {
				no_deployed?: boolean
				draft_saved_at?: string
			}
			const args = repointedAgent(draft?.args, from, to)
			if (draft && args) {
				const query = { workspace, itemKind: 'resource' as const, path }
				// Else the save has no baseline, and overwrites a newer draft.
				if (draft_saved_at) UserDraftDbSyncer.recordRemoteSync(query, draft_saved_at)
				UserDraft.save('resource', path, { ...draft, args }, { workspace })
				// An open editor saves from an effect.
				await tick()
				await settleAgentDraft(path, workspace)
			}
			const deployed = no_deployed ? undefined : repointedAgent(response.value as any, from, to)
			if (deployed) {
				await ResourceService.updateResource({
					workspace,
					path,
					requestBody: {
						value: deployed,
						preserve_on_behalf_of: deployed.on_behalf_of ? true : undefined
					}
				})
				markAgentWritten(workspace, path)
			}
		} catch (e: any) {
			throw new Error(
				`The script moved to ${to}, but the agent ${path} still uses ${from}: ${e?.body ?? e?.message ?? e}`
			)
		}
	}
}

/**
 * The script drafts a test of this flow runs, for the deploy to offer. Throws where
 * `draftedScriptPaths` reads a failure as none: a deploy must not claim there are no drafts.
 * `agents` are the drafts of the agents it links, whose tools can run scripts the flow does not name.
 */
export async function loadLinkedScriptDrafts(
	value: FlowValue,
	agents: Pick<LinkedAgentDraft, 'path' | 'args'>[],
	workspace: string | undefined,
	flowPath?: string
): Promise<LinkedScriptDraft[]> {
	const candidates = linkedDraftCandidates([value, agents.map((a) => a.args)]).split('\n')
	if (!workspace || !candidates.some((c) => /^(script|agent):./.test(c))) return []
	const names = (v: unknown, path: string) =>
		linkedDraftCandidates(v).split('\n').includes(`script:${path}`)
	const named = linkedScriptPaths([value, agents.map((a) => a.args)])
	// Before the listing, which only sees stored drafts.
	await Promise.all(named.map((path) => settleDraft('script', path, workspace)))
	const linked = await DraftService.listLinkedDrafts({
		workspace,
		requestBody: { flow: { value: $state.snapshot(value) as FlowValue } }
	})
	const linkedAgents = async (path: string): Promise<ToolAgent[]> => {
		const found = new Map<string, ToolAgent>()
		for (const { path: agent, args } of agents) {
			if (repointedAgent(args, path, '')) found.set(agent, { path: agent })
		}
		await Promise.all(
			linkedAgentPaths(value).map(async (agent) => {
				try {
					const a = await ResourceService.getResource({ workspace, path: agent })
					const v = a.value as any
					if (!repointedAgent(v, path, '')) return
					found.set(agent, {
						path: agent,
						deployed: { extraPerms: a.extra_perms ?? {}, runsAs: v.on_behalf_of }
					})
				} catch (e) {
					if (!isExpectedLinkFailure(e)) throw e
				}
			})
		)
		return [...found.values()]
	}
	const drafts = await Promise.all(
		linked
			.filter((d) => d.kind === 'script')
			.map(async ({ path }): Promise<LinkedScriptDraft | undefined> => {
				// Again for what only the server saw a link to: deploying a stored draft drops an edit
				// whose save has not landed.
				await settleDraft('script', path, workspace)
				const r = (await ScriptService.getScriptByPath({
					workspace,
					path,
					getDraft: true
				})) as Script & { draft?: { path?: string }; no_deployed?: boolean }
				if (!r.draft) return undefined
				const to = r.draft.path
				const renamedTo = to && to !== path ? to : undefined
				const toolOf = renamedTo ? await linkedAgents(path) : []
				const users = renamedTo ? await otherUsers(path, workspace, flowPath) : []
				return {
					path,
					noDeployed: r.no_deployed === true,
					viaAgents: names(value, path)
						? []
						: agents.filter((a) => names(a.args, path)).map((a) => a.path),
					stale: draftBaseIsStale('script', r),
					extraPerms: r.extra_perms ?? {},
					renamedTo,
					usedElsewhere: users.filter((u) => !toolOf.some((a) => a.path === u)),
					toolOf
				}
			})
	)
	return drafts.filter((d) => d !== undefined)
}

export function setLinkedDraftsContext(drafts: LinkedDrafts): void {
	setContext(CONTEXT_KEY, drafts)
}

export function getLinkedDraftsContext(): LinkedDrafts | undefined {
	return getContext<LinkedDrafts | undefined>(CONTEXT_KEY)
}

/** The workspace script this step would run from a draft, by the server's rule
 *  (`swappable_script`): a pinned hash, a hub script, a step handed the flow input as is, or one
 *  running the script's preprocessor runs the deployed version. */
export function draftableScriptPath(module: FlowModule): string | undefined {
	const v = module.value
	if (v.type !== 'script' || v.path.startsWith('hub/')) return undefined
	// Neither key is in the client's types: steps written as YAML or by an AI can carry them.
	const loose = module as {
		apply_preprocessor?: boolean
		value: { pass_flow_input_directly?: boolean }
	}
	if (v.hash || loose.value.pass_flow_input_directly || loose.apply_preprocessor) return undefined
	return v.path
}

export type OwnScriptDraft = {
	/** Where it deploys to, which for a new script is not where the draft is stored. */
	path?: string
	content: string
	language: Script['language']
	schema?: unknown
	tag?: string
}

/** The user's own draft of a script, as a test run takes it: a codebase or multi-file draft runs
 *  the deployed version (`script_code`), so it reads as none. */
export async function ownScriptDraft(
	path: string,
	workspace: string
): Promise<OwnScriptDraft | undefined> {
	const value = (await DraftService.getOwnDraft({ workspace, kind: 'script', path }))?.value as
		| (Partial<OwnScriptDraft> & { codebase?: string; modules?: Record<string, unknown> })
		| undefined
	if (
		!value ||
		typeof value.content !== 'string' ||
		!value.language ||
		value.codebase ||
		Object.keys(value.modules ?? {}).length > 0
	) {
		return undefined
	}
	return value as OwnScriptDraft
}

/** The workspace scripts named here that a test run would take from a draft, each once. */
export function linkedScriptPaths(value: unknown): string[] {
	const named = linkedDraftCandidates(value)
		.split('\n')
		.filter((c) => /^script:./.test(c))
	return [...new Set(named.map((c) => c.slice('script:'.length)))]
}

/** Every path a step of this flow names that could have a draft, with what decides whether it is
 *  swapped, as one string to react on: the linked set only changes when one of these does. */
export function linkedDraftCandidates(value: unknown): string {
	const out: string[] = []
	const visit = (node: unknown) => {
		if (Array.isArray(node)) return node.forEach(visit)
		if (!node || typeof node !== 'object') return
		const m = node as Record<string, any>
		const v = m.value
		if (v && typeof v === 'object' && typeof m.id === 'string') {
			if (v.type === 'script') out.push(`script:${draftableScriptPath(m as FlowModule) ?? ''}`)
			if (v.type === 'aiagent' && typeof v.agent === 'string') out.push(`agent:${v.agent}`)
		}
		for (const child of Object.values(m)) visit(child)
	}
	visit(value)
	return out.sort().join('\n')
}
