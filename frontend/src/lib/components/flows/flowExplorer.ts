import type { FlowModule, InputTransform, OpenFlow } from '$lib/gen'
import { collectDescendantFlowModules, getChildModuleBranches } from './flowTree'

type ModuleBranches = FlowModule[][]

/**
 * Returns read-only child-module branches for explorer/search-style consumers.
 * Structural knowledge lives in `flowTree.ts`; this file is a thin read-only adapter.
 */
export function getSubModules(flowModule: FlowModule): ModuleBranches {
	return getChildModuleBranches(flowModule)
}

export function getAllSubmodules(flowModule: FlowModule): ModuleBranches {
	return getSubModules(flowModule).map((modules) => {
		return modules.flatMap((module) => [module, ...collectDescendantFlowModules(module)])
	})
}

export function getAllModules(
	flow_modules: FlowModule[],
	failure_module?: FlowModule
): FlowModule[] {
	let modules = [
		...flow_modules,
		...flow_modules.map((x) => getAllSubmodules(x).flat()),
		...(failure_module ? [failure_module] : [])
	].flat()
	return modules
}

export function getDependentComponents(id: string, flow: OpenFlow): Record<string, string[]> {
	let modules = getAllModules(flow.value.modules, flow.value.failure_module)
	return filterDependentComponents(modules, id)
}

function filterDependentComponents(modules: FlowModule[], id: string): Record<string, string[]> {
	return id == 'Input'
		? Object.fromEntries(
				modules
					.map((mod) => [mod.id, getModuleExprs(mod).filter((expr) => expr.includes(`flow_input`))])
					.filter((x) => x[1].length > 0)
			)
		: Object.fromEntries(
				modules
					.map((mod) => [
						mod.id,
						getModuleExprs(mod).filter((expr) => {
							return replaceId(expr, id, `${id}_`) !== expr
						})
					])
					.filter((x) => x[1].length > 0)
			)
}

/** Rewrites `results.<id>` and `results?.<id>` without touching ids that only start with `id`. */
export function replaceId(expr: string, id: string, newId: string): string {
	const escaped = id.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
	return expr.replace(
		new RegExp(`\\bresults(\\?)?\\.${escaped}\\b`, 'g'),
		(_, optional) => `results${optional ?? ''}.${newId}`
	)
}

export type ModuleExpr = { expr: string; set: (expr: string) => void }

function jsTransformExpr(t: { type: string; expr?: string } | undefined): ModuleExpr[] {
	if (t?.type !== 'javascript' || typeof t.expr !== 'string') return []
	return [{ expr: t.expr, set: (expr) => (t.expr = expr) }]
}

function conditionExpr(c: { expr: string } | undefined): ModuleExpr[] {
	if (!c?.expr) return []
	return [{ expr: c.expr, set: (expr) => (c.expr = expr) }]
}

/**
 * Every JavaScript expression a step evaluates. A step id rename rewrites exactly these and its
 * preview lists exactly these, so a field missing here is shown as unaffected and keeps the old
 * id, which fails every run after deploy.
 */
export function getModuleExprSlots(mod: FlowModule): ModuleExpr[] {
	const slots: ModuleExpr[] = [
		...conditionExpr(mod.skip_if),
		...conditionExpr(mod.stop_after_if),
		...conditionExpr(mod.stop_after_all_iters_if),
		...jsTransformExpr(mod.sleep),
		...jsTransformExpr(mod.timeout),
		...jsTransformExpr(mod.suspend?.user_groups_required)
	]
	const value = mod.value
	if ('input_transforms' in value && value.input_transforms) {
		// An AI agent's provider and memory transforms share the `{ type: 'javascript', expr }` shape.
		for (const t of Object.values(value.input_transforms) as InputTransform[]) {
			slots.push(...jsTransformExpr(t))
		}
	}
	if (value.type === 'forloopflow') {
		slots.push(
			...jsTransformExpr(value.iterator),
			...jsTransformExpr(value.parallelism),
			...jsTransformExpr(value.failure_threshold),
			...jsTransformExpr(value.iteration_label)
		)
	} else if (value.type === 'whileloopflow') {
		slots.push(...jsTransformExpr(value.parallelism), ...jsTransformExpr(value.failure_threshold))
	} else if (value.type === 'branchone') {
		for (const branch of value.branches) {
			slots.push(...conditionExpr(branch))
		}
	} else if (value.type === 'trycatch') {
		if (value.catch_if) {
			slots.push({ expr: value.catch_if, set: (expr) => (value.catch_if = expr) })
		}
	} else if (value.type === 'branchall') {
		slots.push(...jsTransformExpr(value.parallelism))
	} else if (value.type === 'aiagent') {
		for (const inputs of Object.values(value.tool_inputs ?? {})) {
			for (const t of Object.values(inputs)) {
				slots.push(...jsTransformExpr(t))
			}
		}
	}
	return slots
}

function getModuleExprs(x: FlowModule): string[] {
	return getModuleExprSlots(x).map((slot) => slot.expr)
}

export function getDependeeAndDependentComponents(
	id: string,
	modules: FlowModule[],
	failure_module: FlowModule | undefined
): { dependees: Record<string, string[]>; dependents: Record<string, string[]> } {
	let all_modules = getAllModules(modules, failure_module)
	let module = all_modules.find((x) => x.id === id)
	let allIds: [string, string][] = [
		['Input', 'flow_input'],
		...all_modules.map((x) => [x.id, `results.${x.id}`] as [string, string])
	]
	let dependees = {}
	if (module) {
		getModuleExprs(module).forEach((expr) => {
			allIds.forEach((y) => {
				if (expr.includes(y[1])) {
					dependees[y[0]] = dependees[y[0]] ?? []
					dependees[y[0]].push(expr)
				}
			})
		})
	}
	let dependents = filterDependentComponents(all_modules, id)
	return { dependees, dependents }
}

// export function getAllDependencies(
// 	flow_modules: FlowModule[],
// 	failure_module: FlowModule | undefined
// ): Record<string, string[]> {
// 	let modules = getAllModules(flow_modules, failure_module)
// 	let allIds: [string, string][] = [
// 		['flow_input', 'flow_input'],
// 		...modules.map((x) => [x.id, `results.${x.id}`] as [string, string])
// 	]
// 	let deps: Record<string, string[]> = {}
// 	function filterExprs(source, ...exprs: string[]) {
// 		exprs.forEach((x) => {
// 			let f = allIds.find((y) => x.includes(y[1]))
// 			if (f) {
// 				deps[source] = deps[source] ?? []
// 				deps[source].push(f[0])
// 			}
// 		})
// 	}

// 	modules.forEach((x) => {
// 		if (x.value.type === 'forloopflow') {
// 			filterExprs(x.id, ...getExpr(x.value.iterator))
// 		} else if (x.value.type === 'branchone') {
// 			x.value.branches.map((branch) => {
// 				filterExprs(x.id, branch.expr)
// 			})
// 		} else if (
// 			x.value.type === 'flow' ||
// 			x.value.type === 'script' ||
// 			x.value.type == 'rawscript'
// 		) {
// 			filterExprs(x.id, ...exprsOfInputTransforms(x.value.input_transforms))
// 			filterExprs(x.id, ...getExpr(x.sleep))
// 			if (x.stop_after_if?.expr) {
// 				filterExprs(x.id, x.stop_after_if.expr)
// 			}
// 			filterExprs(x.id, ...getExpr(x.sleep))
// 		}
// 	})
// 	return deps
// }
