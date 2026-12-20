import type { CompletedJob } from '$lib/gen'
import type { GraphModuleState } from '$lib/components/graph'
import { getChildModuleBranches } from '../flowTree'
import { dfsByModule } from '../previousResults'

/** Use the steps and order that ran. A partial test can omit a step even in the chosen branch. */
export function whyStepDidNotRun(
	id: string,
	job: Pick<CompletedJob, 'canceled' | 'raw_flow' | 'flow_status'>,
	states: Record<string, Pick<GraphModuleState, 'branchChosen' | 'skipped'>>,
	through?: string
): string | undefined {
	if (job.canceled) return 'This run was canceled before this step.'
	const modules = job.raw_flow?.modules
	if (!modules) return
	const ancestors = dfsByModule(id, modules)
	const top = ancestors.at(-1)
	if (!top) return through ? `The test up to step ${through} did not include this step.` : undefined

	const failed = job.flow_status?.modules?.findLast((step) => step.type === 'Failure')?.id
	if (failed) {
		const failedAt = modules.findIndex((step) => step.id === failed)
		if (failedAt >= 0 && failedAt < modules.indexOf(top)) {
			return `This run failed at step ${failed}, before this step.`
		}
	}
	for (const [i, parent] of ancestors.entries()) {
		if (i === 0 || parent.value.type !== 'branchone') continue
		const state = states[parent.id]
		if (state?.skipped || state?.branchChosen == null) continue
		// The graph and getChildModuleBranches both put the default branch at index zero.
		const chosen = getChildModuleBranches(parent)[state.branchChosen]
		if (chosen && !chosen.includes(ancestors[i - 1])) return 'This run took another branch.'
	}
}
