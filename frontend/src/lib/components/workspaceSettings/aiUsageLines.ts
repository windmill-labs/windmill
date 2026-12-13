import { AGENT_STEP_ID, agentOfChatPath } from '../flows/conversations/agentEditorChat'

/** The icon the workspace lists draw for what ran: an evaluation and its judges run as the agent. */
export type LineKind = 'agent' | 'flow'

export type LineInfo = {
	kind: LineKind
	title: string
	/** The path the title belongs to, shown under it. */
	subtitle?: string
	/** The page the line's name opens. */
	href?: string
}

// The steps the worker files an evaluation's agent and judges under (`USAGE_EVAL_AGENT`, `USAGE_EVAL_JUDGE`).
const EVAL_AGENT = '__wm_eval_agent'
const EVAL_JUDGE = '__wm_eval_judge_'
const PREVIEW = 'tmp/main/'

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
	if (step.startsWith(PREVIEW)) {
		return { kind: 'flow', title: step.slice(PREVIEW.length), subtitle: 'Preview without path' }
	}
	return {
		kind: 'flow',
		title: id,
		subtitle: flow,
		href: `/flows/edit/${flow}?selected=${encodeURIComponent(id)}`
	}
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
