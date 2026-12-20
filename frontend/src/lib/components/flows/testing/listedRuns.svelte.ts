import { JobService, type Job, type RestartedFrom } from '$lib/gen'
import { forLater } from '$lib/forLater'
import type { FlowTestSession } from './flowTestSession.svelte'
import type { PreviewHistory } from './previewHistory'
import { stepRevision } from '$lib/components/graph/flowRunEditedSteps'
import { topLevelSteps, type RunSteps } from './runsOfFlow'
import { chosenBranches, onlyBranch } from '../flowRunBranches'
import { runFailure } from './iterationRun'

export function historyOutcome(job: Job | undefined): string | undefined {
	const failure = runFailure(job)
	if (!failure) return onlyBranch(chosenBranches(job))
	const name = failure.summary || `Step ${failure.id}`
	if (failure.itemLabel && Object.values(job?.args ?? {}).includes(failure.itemLabel)) return name
	return failure.iteration
		? `${name} · ${failure.itemLabel || `Iteration ${failure.iteration.index + 1}`}`
		: name
}

/** A job summary with what the history list needs from the full job. */
export type RunDetail = Job & {
	/** The step the run was started at, when it continues an earlier run. */
	startedAtStep: string | undefined
	/** That earlier run. */
	continuesRun: string | undefined
	steps: RunSteps | undefined
	stepJobs?: Record<string, string | undefined>
	revision?: string
	outcome?: string
}

/** What is known of the runs of the flow in one editor, shared by the list and the run's page. */
export class ListedRuns {
	constructor(readonly scope: PreviewHistory) {}

	// One request per run for the editor session: a run's inputs, the flow it used and the step
	// it was started at do not change. The whole job is not kept, its flow can be large.
	#details = new Map<string, Promise<RunDetail>>()

	detail(workspace: string, id: string): Promise<RunDetail> {
		let detail = this.#details.get(id)
		if (!detail) {
			detail = JobService.getJob({ workspace, id, noLogs: true, noCode: true }).then((job) => {
				const restartedFrom = (job.flow_status as { restarted_from?: RestartedFrom } | undefined)
					?.restarted_from
				const summary = { ...job }
				delete summary.raw_flow
				delete summary.flow_status
				if ('result' in summary) delete summary.result
				// A referenced preview may be missing from the path listing, so the next poll
				// must be able to pick up its completion here.
				if (job.type === 'QueuedJob') this.#details.delete(id)
				return {
					...summary,
					stepJobs:
						job.flow_status?.modules &&
						Object.fromEntries(job.flow_status.modules.map(({ id, job }) => [id, job])),
					outcome: historyOutcome(job),
					revision: stepRevision(job.raw_flow),
					startedAtStep: restartedFrom?.step_id,
					continuesRun: restartedFrom?.flow_job_id,
					steps: topLevelSteps(job.raw_flow)
				}
			})
			// A failed request is asked again at the next load.
			detail.catch(() => this.#details.delete(id))
			this.#details.set(id, detail)
		}
		return detail
	}

	async previews(seen: Set<string>, limit: number, step?: string, flowsOnly = false) {
		const { workspace } = this.scope
		if (!workspace) return []
		const ids = this.scope
			.ids(step)
			.filter((id) => !(flowsOnly && this.scope.test(id)?.step))
			.slice(0, limit)
			.filter((id) => !seen.has(id))
		const details = await Promise.all(
			ids.map((id) => this.detail(workspace, id).catch(() => undefined))
		)
		return details.filter(
			(job): job is RunDetail =>
				!!job &&
				!job.parent_job &&
				!job.is_flow_step &&
				(job.job_kind === 'preview' ||
					job.job_kind === 'flowpreview' ||
					(job.job_kind === 'flow' &&
						!!job.script_path &&
						!!this.scope.test(job.id)?.step &&
						this.scope.test(job.id)?.subflow === job.script_path)) &&
				!(job.type === 'CompletedJob' && job.deleted)
		)
	}

	#jobsAtPath(
		workspace: string,
		path: string,
		limit: number,
		include: 'all' | 'flows' | 'tests',
		scriptPaths?: string
	) {
		const common = { workspace, hasNullParent: true, perPage: limit }
		return Promise.all([
			path
				? JobService.listJobs({
						...common,
						scriptPathExact: path,
						jobKinds: include === 'tests' ? 'flowpreview' : 'flow,flowpreview'
					})
				: [],
			path && include !== 'flows'
				? JobService.listJobs({
						...common,
						// Another draft can call scripts absent from this one. Its step
						// previews are identified by their flow argument, not their script folder.
						scriptPathStart:
							include === 'tests'
								? undefined
								: scriptPaths
									? `${path}/,${scriptPaths}`
									: `${path}/`,
						jobKinds: 'preview',
						args: JSON.stringify({ _FLOW_PATH: path })
					})
				: []
		] as const)
	}

	// A proposed path can be shared by unrelated drafts. Matches are links to the
	// original runs, never a source of inputs or step results for this draft.
	async otherTests(path: string, limit: number) {
		const { origin, workspace } = this.scope
		if (!workspace || !origin || !path || path === origin || path.includes(','))
			return { jobs: [], more: false }
		const [flows, steps] = await this.#jobsAtPath(workspace, path, limit, 'tests')
		this.scope.refresh()
		const jobs = [...flows, ...steps]
			.filter(
				(job) =>
					!job.parent_job &&
					!job.is_flow_step &&
					!this.scope.test(job.id) &&
					!(job.type === 'CompletedJob' && job.deleted) &&
					(job.job_kind === 'preview' ||
						(job.job_kind === 'flowpreview' && job.script_path === path))
			)
			.sort((a, b) => Date.parse(b.created_at ?? '') - Date.parse(a.created_at ?? ''))
		return { jobs, more: flows.length >= limit || steps.length >= limit }
	}

	async load(scriptPaths: string, limit: number, flowsOnly: boolean) {
		const scope = this.scope
		const { origin, workspace } = scope
		if (!workspace) return { scope, loaded: [], more: false }
		const [flows, previews] = await this.#jobsAtPath(
			workspace,
			origin,
			limit,
			flowsOnly ? 'flows' : 'all',
			scriptPaths
		)
		scope.refresh()
		// A subflow run also belongs to the deployed flow's own history.
		const jobs = [...flows, ...previews].filter(
			(job) => job.job_kind === 'flow' || !scope.belongsElsewhere(job.id)
		)
		const extra = await this.previews(
			new Set(jobs.map((job) => job.id)),
			limit,
			undefined,
			flowsOnly
		)
		// A schedule queues its next run ahead of time; a run someone scheduled for later is theirs.
		const all = [...jobs, ...extra]
			.filter(
				(job) =>
					!(
						job.type === 'QueuedJob' &&
						!job.running &&
						(job.schedule_path || job.trigger_kind === 'schedule') &&
						forLater(job.scheduled_for ?? Date.now())
					) && !(flowsOnly && scope.test(job.id)?.step)
			)
			.sort((a, b) => Date.parse(b.created_at ?? '') - Date.parse(a.created_at ?? ''))
		const byId = new Map(extra.map((job) => [job.id, job]))
		const loaded = await Promise.all(
			all.slice(0, limit).map(async (job) => ({
				job,
				detail:
					byId.get(job.id) ??
					(job.job_kind === 'preview'
						? undefined
						: await this.detail(workspace, job.id).catch(() => undefined))
			}))
		)
		return {
			scope,
			loaded,
			more: all.length >= limit || flows.length >= limit || previews.length >= limit
		}
	}
}

const bySession = new WeakMap<PreviewHistory, ListedRuns>()

export function listedRuns(session: FlowTestSession): ListedRuns {
	let listed = bySession.get(session.history)
	if (!listed) {
		listed = new ListedRuns(session.history)
		bySession.set(session.history, listed)
	}
	return listed
}
