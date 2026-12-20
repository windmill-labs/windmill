import type { FlowModule } from '$lib/gen'
import { getChildModuleBranches, isAuthoredStep } from '../flows/flowTree'

type Parent = { id: string; branch: number }
type Section = { step: FlowModule; parents: Parent[]; children: number }

// Count the widest simultaneous set of columns. A sequence reuses its columns,
// while the arms of a choice have to fit next to each other.
export function outlineStructure(modules: FlowModule[], fromRun = false) {
	const steps = new Map<string, Section>()
	let deepest = 0
	let supported = true
	function visit(items: FlowModule[], parents: Parent[]): number {
		let width = 1
		for (const step of items) {
			if (fromRun && !isAuthoredStep(step)) continue
			if (step.value.type === 'aiagent' || step.value.type === 'aidecision') {
				supported = false
				continue
			}
			const before = steps.size
			const lanes = getChildModuleBranches(step).reduce(
				(sum, branch, index) => sum + visit(branch, [...parents, { id: step.id, branch: index }]),
				0
			)
			steps.set(step.id, { step, parents, children: steps.size - before })
			width = Math.max(width, lanes)
			deepest = Math.max(deepest, parents.length)
		}
		return width
	}
	const width = visit(modules, [])
	return { steps, supported, width, deep: deepest >= 3 || width > 3 }
}

export type OutlineStructure = ReturnType<typeof outlineStructure>
