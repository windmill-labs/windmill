import { deepEqual } from 'fast-equals'
import sum from 'hash-sum'
import type { FlowModule, FlowValue } from '$lib/gen'
import { computeFlowModuleDiff } from '$lib/components/flows/flowDiff'
import { collectFlowNodes, getChildModuleBranches } from '$lib/components/flows/flowTree'
import { getModuleExprs } from '$lib/components/flows/flowExplorer'
import { resultReferences } from '$lib/components/flows/previousResults'
import { withoutUnsetFields } from '$lib/components/assets/lib'
import { withoutUnsetStaticValue } from '$lib/components/flows/stepReview'

/**
 * The step alone: its nested steps as ids, so that editing one marks it and not the loop or
 * branch around it, and without its lock, which the editor drops when it reloads a step.
 */
function ownStep(module: FlowModule): Record<string, unknown> {
	const ids = (modules: unknown) =>
		Array.isArray(modules) ? modules.map((m: FlowModule) => m?.id) : modules
	const value: Record<string, unknown> = { ...module.value }
	delete value.lock
	if (Array.isArray(value.assets) && value.assets.length) {
		value.assets = value.assets.map(withoutUnsetFields)
	} else {
		delete value.assets
	}
	for (const key of ['modules', 'default', 'tools']) {
		if (key in value) value[key] = ids(value[key])
	}
	// The worker writes these defaults into raw_flow even when the editor left them implicit.
	if (value.type === 'forloopflow' || value.type === 'whileloopflow') {
		value.skip_failures ??= value.type === 'forloopflow'
		if (value.type === 'forloopflow') value.parallel ??= false
	}
	if (value.type === 'branchall') value.parallel ??= true
	if (Array.isArray(value.branches)) {
		value.branches = value.branches.map((branch: { modules?: unknown }) => ({
			expr: '',
			skip_failure: false,
			parallel: true,
			...branch,
			modules: ids(branch?.modules)
		}))
	}
	// Enabled pins replace the output consumed by later steps. A disabled pin is inert.
	const step = { ...module }
	if (module.mock?.enabled) {
		step.mock = {
			enabled: true,
			preview_only: !!module.mock.preview_only,
			return_value: module.mock.return_value
		}
	} else {
		delete step.mock
	}
	// The editor writes some options out as false where the saved flow leaves them out.
	for (const [key, option] of Object.entries(step)) {
		if (option === false) delete (step as Record<string, unknown>)[key]
	}
	// Through JSON, which drops the keys the editor leaves set to undefined.
	return JSON.parse(
		JSON.stringify({ ...step, value }, (_key, field) => withoutUnsetStaticValue(field))
	)
}

/** A changed child can change its parent's output without changing which path was
 * taken. Keep affected outputs separate from the paths that need to lose their marks. */
export function staleStepIds(
	flow: FlowValue,
	changed: string[],
	reordered?: ReadonlySet<string>
): ReadonlySet<string> {
	const ids = new Set(changed)
	if (!ids.size) return ids
	const outputs = new Set(ids)
	const parents = new Map<string, string>()
	const prior = new Set<string>()
	let afterMove = false
	for (const { module, location } of collectFlowNodes(flow)) {
		const id = module.id
		const parent = 'parentId' in location ? location.parentId : undefined
		if (parent) parents.set(id, parent)
		if (reordered?.has(id)) afterMove = true
		if (afterMove || (parent && ids.has(parent))) ids.add(id)
		if (!ids.has(id)) {
			for (const expr of getModuleExprs(module)) {
				if (!expr) continue
				for (const ref of resultReferences(expr, () => prior)) {
					if (outputs.has(ref)) ids.add(id)
					if (ids.has(id)) break
				}
				if (ids.has(id)) break
			}
		}
		if (ids.has(id)) {
			outputs.add(id)
			for (
				let ancestor = parent;
				ancestor && !outputs.has(ancestor);
				ancestor = parents.get(ancestor)
			) {
				outputs.add(ancestor)
			}
		}
		prior.add(id)
	}
	return ids
}

function runSettings(flow: FlowValue): Record<string, unknown> {
	return {
		'Skip condition': flow.skip_expr || undefined,
		'Early return': flow.early_return || undefined,
		'Flow variables': flow.flow_env ?? {},
		'Chat input': !!flow.chat_input_enabled
	}
}

export function changedRunSettings(ran: FlowValue, draft: FlowValue): string[] {
	const before = runSettings(ran)
	const after = runSettings(draft)
	return Object.keys(before).filter((name) => !deepEqual(before[name], after[name]))
}

const ELIDED_CODE = '...'

/** History needs a hint for each row without retaining every run's scripts in memory.
 * The selected run is always checked against its full steps. */
export function stepRevision(flow: FlowValue | undefined): string | undefined {
	if (!flow) return
	const steps = collectFlowNodes(withoutServerSteps(flow))
	if (
		steps.some(
			({ module }) => module.value.type === 'rawscript' && module.value.content === ELIDED_CODE
		)
	)
		return
	const values = steps.map(({ module, location }) => {
		const { summary: _summary, ...step } = ownStep(module)
		return { location, step }
	})
	return sum(
		changedRunSettings({ modules: [] }, flow).length ? [runSettings(flow), values] : values
	)
}

/**
 * The run's flow without the steps the server adds to the saved flow: after an approval step that
 * ends a branch or a loop, a step `<id>-v` that nobody wrote.
 */
function withoutServerSteps(value: FlowValue): FlowValue {
	const clean = (modules: FlowModule[] | undefined): FlowModule[] | undefined =>
		modules
			?.filter((module, i) => !(i > 0 && module.id === `${modules[i - 1].id}-v`))
			.map((module) => {
				const v = module.value as Record<string, any>
				const next: Record<string, any> = { ...v }
				if (Array.isArray(v.modules)) next.modules = clean(v.modules)
				if (Array.isArray(v.default)) next.default = clean(v.default)
				if (Array.isArray(v.branches)) {
					next.branches = v.branches.map((branch: { modules?: FlowModule[] }) => ({
						...branch,
						modules: clean(branch.modules)
					}))
				}
				return { ...module, value: next } as FlowModule
			})
	return { ...value, modules: clean(value.modules) ?? [] }
}

// Compare positions among surviving siblings only. Inserting a step shifts every later index.
function reorderedSteps(before: FlowModule[], after: FlowModule[], moved = new Set<string>()) {
	const previous = new Map(before.map((step) => [step.id, step]))
	const current = new Set(after.map((step) => step.id))
	const shared = [...previous.keys()].filter((id) => current.has(id))
	let index = 0
	for (const step of after) {
		const original = previous.get(step.id)
		if (!original) continue
		if (step.id !== shared[index++]) moved.add(step.id)
		const branches = getChildModuleBranches(original)
		getChildModuleBranches(step).forEach((children, i) => {
			if (branches[i]) reorderedSteps(branches[i], children, moved)
		})
	}
	return moved
}

/**
 * The steps a flow changed, moved or dropped since a run of it, the steps it only renamed, which
 * run as they did, and the steps it gained.
 */
export function stepsEditedSinceRun(
	ranFlow: FlowValue,
	flow: FlowValue
): { changed: string[]; renamed: string[]; added: string[]; reordered: ReadonlySet<string> } {
	const run = withoutServerSteps(ranFlow)
	const { beforeActions, afterActions } = computeFlowModuleDiff(run, flow)
	const stepsOf = (value: FlowValue) =>
		new Map(collectFlowNodes(value).map(({ module }) => [module.id, module]))
	const ran = stepsOf(run)
	const current = stepsOf(flow)
	const reordered = reorderedSteps(run.modules, flow.modules)
	const changed: string[] = []
	const renamed: string[] = []
	for (const [id, before] of ran) {
		const moved = reordered.has(id)
		if (!moved && !beforeActions[id]) continue
		const after = current.get(id)
		if (moved || beforeActions[id].action !== 'modified' || !after) {
			changed.push(id)
			continue
		}
		const { summary: nameInRun, ...stepInRun } = ownStep(before)
		const { summary: nameNow, ...stepNow } = ownStep(after)
		// A run read without its code holds "..." in its place: the code cannot be compared.
		const runValue = stepInRun.value as Record<string, unknown>
		if (runValue?.content === ELIDED_CODE) {
			delete runValue.content
			delete (stepNow.value as Record<string, unknown>).content
		}
		if (!deepEqual(stepInRun, stepNow)) changed.push(id)
		else if (nameInRun !== nameNow) renamed.push(id)
	}
	const added = Object.keys(afterActions).filter(
		(id) => afterActions[id].action === 'added' && !(id in beforeActions)
	)
	return { changed, renamed, added, reordered }
}
