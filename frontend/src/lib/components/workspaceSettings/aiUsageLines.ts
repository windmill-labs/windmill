import { get } from 'svelte/store'
import { scriptPathToHref } from '$lib/scripts'
import { hubBaseUrlStore } from '$lib/stores'
import { AGENT_STEP_ID, agentOfChatPath } from '../flows/conversations/agentEditorChat'

/** The icon the workspace lists draw for what ran: an evaluation and its judges run as the agent. */
export type LineKind = 'agent' | 'script' | 'app' | 'flow'

export type LineInfo = {
	kind: LineKind
	title: string
	/** The flow a step's title belongs to, shown before it. */
	crumb?: string
	/** The path the title belongs to, shown under it. */
	subtitle?: string
	/** The page the line's name opens. */
	href?: string
}

// The steps the worker files an evaluation's agent and judges under (`USAGE_EVAL_AGENT`, `USAGE_EVAL_JUDGE`).
const EVAL_AGENT = '__wm_eval_agent'
const EVAL_JUDGE = '__wm_eval_judge_'
export const NO_PATH = 'tmp/main'
const PREVIEW = `${NO_PATH}/`

/** The step a step's spend is shown under: a judge only runs inside an evaluation, so it adds up
 * into it. */
export function useKey(step: string): string {
	const cut = step.lastIndexOf('/')
	return step.slice(cut + 1).startsWith(EVAL_JUDGE) ? `${step.slice(0, cut)}/${EVAL_AGENT}` : step
}

/** Where a step ran, named for a reader: a flow step, an evaluation of an agent, a run of a saved
 * agent on its own, or a flow run with no path. */
export function describeStep(step: string): LineInfo {
	const agent = (path: string) => `/agents/get/${path}`
	const cut = step.lastIndexOf('/')
	const flow = step.slice(0, cut)
	const id = step.slice(cut + 1)
	if (id === AGENT_STEP_ID) {
		// No link: the agent's own line already opens its page, the only place either leads.
		return agentOfChatPath(flow)
			? { kind: 'agent', title: 'Chats', subtitle: 'AI chats with this agent' }
			: { kind: 'agent', title: 'Direct runs', subtitle: 'Run form, API, schedules, Slack, apps' }
	}
	if (id === EVAL_AGENT) {
		return {
			kind: 'agent',
			title: 'Evaluations',
			subtitle: 'Test cases and their judges',
			href: `${agent(flow)}?evals=true`
		}
	}
	if (step === NO_PATH) {
		return {
			kind: 'script',
			title: 'Script preview',
			subtitle: 'Test runs in the script and app editors'
		}
	}
	if (step.startsWith(PREVIEW)) {
		return {
			kind: 'flow',
			title: step.slice(PREVIEW.length),
			subtitle: 'Flow preview without path'
		}
	}
	return {
		kind: 'flow',
		crumb: flow.slice(flow.lastIndexOf('/') + 1),
		title: id,
		subtitle: flow,
		href: `/flows/edit/${flow}?selected=${encodeURIComponent(id)}`
	}
}

/** Where a script or an inline agent ran, under a line other than its agent's: a run of a saved
 * agent names that agent, which the agent's own line does not need to. */
export function describeUse(step: string): LineInfo {
	const line = describeStep(step)
	if (line.kind !== 'agent') return line
	const flow = step.slice(0, step.lastIndexOf('/'))
	const agent = agentOfChatPath(flow) ?? flow
	return { ...line, crumb: agent.slice(agent.lastIndexOf('/') + 1), subtitle: agent }
}

/** A saved agent's line, which every step that ran as it adds up into. */
export function describeAgent(path: string): LineInfo {
	return {
		kind: 'agent',
		title: path.slice(path.lastIndexOf('/') + 1),
		subtitle: path,
		href: `/agents/get/${path}`
	}
}

/** What a script's spend ran as, from the `script:<path>` or `app:<path>` the proxy files it
 * under: every place it ran adds up into it. */
export function describeRunnable(owner: string): LineInfo {
	const path = owner.slice(owner.indexOf(':') + 1)
	const kind = owner.startsWith('app:') ? 'app' : 'script'
	return {
		kind,
		title: path.slice(path.lastIndexOf('/') + 1),
		subtitle: path,
		href: kind === 'app' ? `/apps/get/${path}` : scriptPathToHref(path, get(hubBaseUrlStore))
	}
}

/** Where a script or app runnable ran: on its own, as one of an app's runnables, or as a flow step. */
export function describeRunnableUse(owner: string, step: string): LineInfo {
	const path = owner.slice(owner.indexOf(':') + 1)
	if (owner.startsWith('app:')) {
		return step.startsWith(`${path}/`)
			? { kind: 'app', title: step.slice(path.length + 1), subtitle: 'Runnable' }
			: describeRunnable(`script:${step}`)
	}
	if (step === path) {
		return { kind: 'script', title: 'Direct runs', subtitle: 'Run form, API, schedules' }
	}
	return describeUse(step)
}

/** The line every inline AI step, or every inline script step, adds up into, as a saved one's
 * places add up into it. */
export function describeInline(kind: 'agent' | 'script'): LineInfo {
	return {
		kind,
		title: kind === 'agent' ? 'Inline AI agents' : 'Inline scripts',
		subtitle: kind === 'agent' ? 'Written in a flow step' : 'Written in a flow step or an AI agent'
	}
}
