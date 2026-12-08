export type LineKind = 'agent' | 'step' | 'eval' | 'judge' | 'preview'

export type LineInfo = {
	kind: LineKind
	title: string
	/** The path the title belongs to, shown under it. */
	subtitle?: string
	/** The page the line's name opens. */
	href?: string
	/** The path whose runs produced the spend. */
	runs?: string
}

// Step ids the backend gives to a saved agent run on its own and to an evaluation's agent and
// judges (`AGENT_STEP_ID`, `ai_evals::run::AGENT_NODE_ID`, `scorer_module_id`).
const AGENT_ROOT = /^(.+?)(\.chat)?\/__wm_agent_root$/
const EVAL_AGENT = /^(.+)\/__wm_eval_agent$/
const EVAL_JUDGE = /^(.+)\/__wm_eval_judge_([^/]+)$/
const PREVIEW = 'tmp/main/'

/** Where a step ran, named for a reader: a flow step, an evaluation of an agent or one of its
 * judges, a run of a saved agent on its own, or a flow run with no path. */
export function describeStep(step: string): LineInfo {
	const agent = (path: string) => `/agents/get/${path}`
	let m = step.match(AGENT_ROOT)
	if (m) return { kind: 'agent', title: 'Run on its own', href: agent(m[1]), runs: m[1] }
	m = step.match(EVAL_AGENT)
	if (m)
		return { kind: 'eval', title: 'Evaluations', subtitle: m[1], href: agent(m[1]), runs: m[1] }
	m = step.match(EVAL_JUDGE)
	if (m) {
		return { kind: 'judge', title: `Judge ${m[2]}`, subtitle: m[1], href: agent(m[1]), runs: m[1] }
	}
	if (step.startsWith(PREVIEW)) {
		return { kind: 'preview', title: step.slice(PREVIEW.length), subtitle: 'Preview without path' }
	}
	const cut = step.lastIndexOf('/')
	const flow = step.slice(0, cut)
	const id = step.slice(cut + 1)
	return {
		kind: 'step',
		title: id,
		subtitle: flow,
		href: `/flows/edit/${flow}?selected=${encodeURIComponent(id)}`,
		runs: flow
	}
}

/** Where a saved agent ran: its conversations are runs on its own like any other. */
export function useOf(step: string): string {
	return step.replace(/\.chat(\/__wm_agent_root)$/, '$1')
}

/** A saved agent's line, which every step that ran as it adds up into. */
export function describeAgent(path: string): LineInfo {
	return {
		kind: 'agent',
		title: path.slice(path.lastIndexOf('/') + 1),
		subtitle: path,
		href: `/agents/get/${path}`,
		runs: path
	}
}
