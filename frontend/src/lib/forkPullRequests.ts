import { GitSyncService, type BranchPullRequest } from '$lib/gen'
import { logFeatureUsage } from '$lib/utils/featureUsage'

/** Where a fork's PR badge is shown. */
export type ForkPrBadgePlace = 'banner' | 'workspace_list'

/**
 * `fork_git` telemetry. `pr_open`: a PR badge was followed, keyed `<place>:<state>`.
 * `branch_delete`: a fork's branch was deleted with the fork, keyed by the state of its PR then
 * (`none` without one), to see whether people clean up merged work or abandoned work.
 */
export function logForkGit(
	workspace: string,
	kind: 'pr_open' | 'branch_delete',
	key: `${ForkPrBadgePlace}:${BranchPullRequest['state']}` | BranchPullRequest['state'] | 'none'
) {
	logFeatureUsage('fork_git', kind, { key, workspace })
}

/** The request a fork's PR badge shows, with the branch and repository it came from. */
export type ForkPullRequest = BranchPullRequest & { branch: string; repo: string }

// Each answer costs the git host one API call per repository, and the banner and every fork row
// of the workspace list ask for it: share one answer per workspace for a minute.
const TTL_MS = 60_000
const cache = new Map<string, { at: number; value: Promise<ForkPullRequest | undefined> }>()

/**
 * The pull request that speaks for a fork: an open (or draft) one if there is any, else the most
 * recently updated merged or closed one. A branch can carry a merged PR and a newer open one, and
 * the open one is what deleting the branch would close.
 */
export function pickPullRequest<T extends BranchPullRequest>(prs: T[]): T | undefined {
	const byRecency = (a: T, b: T) => (b.updated_at ?? '').localeCompare(a.updated_at ?? '')
	const live = prs.filter((pr) => pr.state === 'open' || pr.state === 'draft')
	return [...(live.length > 0 ? live : prs)].sort(byRecency)[0]
}

/**
 * The pull request to show for a fork, per `pickPullRequest`. Undefined when the fork has none,
 * the server holds no credential for its repository, or the instance does not serve the route.
 */
export function fetchForkPullRequest(workspace: string): Promise<ForkPullRequest | undefined> {
	const hit = cache.get(workspace)
	if (hit && Date.now() - hit.at < TTL_MS) return hit.value
	const value = GitSyncService.listForkPullRequests({ workspace })
		.then((repos) =>
			pickPullRequest(
				repos.flatMap((r) =>
					r.pull_requests.map((pr) => ({ ...pr, branch: r.branch, repo: r.git_repo_resource_path }))
				)
			)
		)
		.catch(() => undefined)
	cache.set(workspace, { at: Date.now(), value })
	return value
}
