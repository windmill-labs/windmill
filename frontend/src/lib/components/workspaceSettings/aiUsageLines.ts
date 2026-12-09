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

/** Where a step ran, named for a reader: a flow step, an evaluation of an agent or one of its
 * judges, a run of a saved agent on its own, or a flow run with no path. */
export function describeStep(step: string): LineInfo {
	const agent = (path: string) => `/agents/get/${path}`
	const cut = step.lastIndexOf('/')
	const flow = step.slice(0, cut)
	const id = step.slice(cut + 1)
	if (id === AGENT_STEP_ID) {
		const chatOf = agentOfChatPath(flow)
		return {
			kind: 'agent',
			title: chatOf ? 'Conversations' : 'Run on its own',
			href: agent(chatOf || flow)
		}
	}
	if (id === EVAL_AGENT) return { kind: 'agent', title: 'Evaluations', href: agent(flow) }
	if (id.startsWith(EVAL_JUDGE)) {
		return { kind: 'agent', title: `Judge ${id.slice(EVAL_JUDGE.length)}`, href: agent(flow) }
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
