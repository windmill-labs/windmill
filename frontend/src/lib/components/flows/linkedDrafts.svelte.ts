import { getContext, setContext } from 'svelte'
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
	isExpectedLinkFailure,
	linkedAgentPaths,
	settleDraft,
	type LinkedAgentDraft
} from './linkedAgentDrafts'
import { forEachFlowModule } from './dfs'
import { UserDraft } from '$lib/userDraft.svelte'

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
	/** What else runs it at the path a rename takes away. */
	usedElsewhere: string[]
	/** Why it cannot be deployed from the flow. */
	refusal: string | undefined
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

/** Point every step and inline agent tool that runs the latest version of `from` at `to`. */
export function repointScript(value: FlowValue, from: string, to: string): void {
	const roots = [...(value.modules ?? []), value.failure_module, value.preprocessor_module]
	forEachFlowModule(
		roots.filter((m) => m !== undefined && m !== null),
		({ value: v }) => {
			if (v.type === 'script' && v.path === from && !v.hash) v.path = to
		}
	)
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
	/** The saved agents of the flow that have this script as a tool, deployed or in their draft. */
	const agentsRunning = async (path: string) => {
		const deployed = await Promise.all(
			linkedAgentPaths(value).map((agent) =>
				ResourceService.getResource({ workspace, path: agent }).catch((e) => {
					if (isExpectedLinkFailure(e)) return undefined
					throw e
				})
			)
		)
		return [
			...new Set([
				...agents.filter((a) => names(a.args, path)).map((a) => a.path),
				...deployed.filter((a) => a !== undefined && names(a.value, path)).map((a) => a!.path)
			])
		]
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
				const running = renamedTo ? await agentsRunning(path) : []
				return {
					path,
					noDeployed: r.no_deployed === true,
					viaAgents: names(value, path)
						? []
						: agents.filter((a) => names(a.args, path)).map((a) => a.path),
					stale: draftBaseIsStale('script', r),
					extraPerms: r.extra_perms ?? {},
					renamedTo,
					usedElsewhere: renamedTo ? await otherUsers(path, workspace, flowPath) : [],
					// Only the flow's own steps can follow it.
					refusal: running.length
						? `This draft renames the script to ${renamedTo}, but it is a tool of ${running.join(', ')}, which would keep the old path. Deploy the script from its own editor, then update the agent.`
						: undefined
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
