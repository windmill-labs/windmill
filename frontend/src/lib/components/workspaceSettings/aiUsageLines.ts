import { AGENT_STEP_ID, agentOfChatPath } from '../flows/conversations/agentEditorChat'

export type LineKind = 'agent' | 'step' | 'eval' | 'judge' | 'preview'

export type LineInfo = {
	kind: LineKind
	title: string
	/** The path the title belongs to, shown under it. */
	subtitle?: string
	/** The page the line's name opens. */
	href?: string
}

// Step ids the backend gives to an evaluation's agent and judges (`ai_evals::run::AGENT_NODE_ID`,
// `scorer_module_id`).
const EVAL_AGENT = /^(.+)\/__wm_eval_agent$/
const EVAL_JUDGE = /^(.+)\/__wm_eval_judge_([^/]+)$/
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
	let m = step.match(EVAL_AGENT)
	if (m) return { kind: 'eval', title: 'Evaluations', subtitle: m[1], href: agent(m[1]) }
	m = step.match(EVAL_JUDGE)
	if (m) return { kind: 'judge', title: `Judge ${m[2]}`, subtitle: m[1], href: agent(m[1]) }
	if (step.startsWith(PREVIEW)) {
		return { kind: 'preview', title: step.slice(PREVIEW.length), subtitle: 'Preview without path' }
	}
	return {
		kind: 'step',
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
