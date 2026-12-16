import { getContext, setContext } from 'svelte'
import { deepEqual } from 'fast-equals'
import type { FlowModule, FlowValue } from '$lib/gen'
import { computeFlowModuleDiff } from '$lib/components/flows/flowDiff'
import { collectFlowNodes } from '$lib/components/flows/flowTree'

const KEY = 'flowRunEditedSteps'

type EditedSteps = () => ReadonlySet<string> | undefined

/** Steps of the run a graph shows that the flow in the editor has since changed or dropped. */
export function setFlowRunEditedSteps(get: EditedSteps) {
	setContext<EditedSteps>(KEY, get)
}

export function getFlowRunEditedSteps(): EditedSteps | undefined {
	return getContext<EditedSteps | undefined>(KEY)
}

/**
 * The step alone: its nested steps as ids, so that editing one marks it and not the loop or
 * branch around it, and without its lock, which the editor drops when it reloads a step.
 */
function ownStep(module: FlowModule): Record<string, unknown> {
	const ids = (modules: unknown) =>
		Array.isArray(modules) ? modules.map((m: FlowModule) => m?.id) : modules
	const value: Record<string, unknown> = { ...module.value }
	delete value.lock
	if (Array.isArray(value.assets) && value.assets.length === 0) delete value.assets
	for (const key of ['modules', 'default', 'tools']) {
		if (key in value) value[key] = ids(value[key])
	}
	if (Array.isArray(value.branches)) {
		value.branches = value.branches.map((branch: { modules?: unknown }) => ({
			...branch,
			modules: ids(branch?.modules)
		}))
	}
	// Through JSON, which drops the keys the editor leaves set to undefined.
	return JSON.parse(JSON.stringify({ ...module, value }))
}

/**
 * The steps a flow changed, moved or dropped since a run of it, the steps it only renamed, which
 * run as they did, and the steps it gained.
 */
export function stepsEditedSinceRun(
	run: FlowValue,
	flow: FlowValue
): { changed: string[]; renamed: string[]; added: string[] } {
	const { beforeActions, afterActions } = computeFlowModuleDiff(run, flow)
	const stepsOf = (value: FlowValue) =>
		new Map(collectFlowNodes(value).map(({ module }) => [module.id, module]))
	const ran = stepsOf(run)
	const current = stepsOf(flow)
	const changed: string[] = []
	const renamed: string[] = []
	for (const id of Object.keys(beforeActions)) {
		const before = ran.get(id)
		const after = current.get(id)
		if (beforeActions[id].action !== 'modified' || !before || !after) {
			changed.push(id)
			continue
		}
		const { summary: nameInRun, ...stepInRun } = ownStep(before)
		const { summary: nameNow, ...stepNow } = ownStep(after)
		if (!deepEqual(stepInRun, stepNow)) changed.push(id)
		else if (nameInRun !== nameNow) renamed.push(id)
	}
	const added = Object.keys(afterActions).filter(
		(id) => afterActions[id].action === 'added' && !(id in beforeActions)
	)
	return { changed, renamed, added }
}
