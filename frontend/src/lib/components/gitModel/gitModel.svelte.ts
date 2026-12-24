import { createSubscriber } from 'svelte/reactivity'
import { GitModelService, UserService, type GetGitModelResponse, type GitModelPush } from '$lib/gen'

export type GitModelState = GetGitModelResponse

const states: Record<string, GitModelState> = $state({})
const loading = new Map<string, Promise<GitModelState>>()

// A failed read is not cached: taken as "off", it would let Edit open the live editor of a
// workspace whose live is changed only through a review.
function load(workspace: string): Promise<GitModelState> {
	const pending = GitModelService.getGitModel({ workspace }).then(
		(state) => {
			states[workspace] = state
			loading.delete(workspace)
			return state
		},
		(e) => {
			loading.delete(workspace)
			throw e
		}
	)
	loading.set(workspace, pending)
	return pending
}

/**
 * The Git model state of `workspace`, read once per workspace and shared by every reader.
 * Undefined until an answer lands; a read that failed is tried again on the next call.
 */
export function gitModelState(workspace: string | undefined): GitModelState | undefined {
	if (!workspace) return undefined
	const state = states[workspace]
	if (!state && !loading.has(workspace)) load(workspace).catch(() => {})
	return state
}

/**
 * The Git model state of `workspace`, waiting for the read in flight or starting one.
 * Undefined when the server did not answer.
 */
export async function gitModelStateReady(workspace: string): Promise<GitModelState | undefined> {
	const state = states[workspace]
	if (state) return state
	try {
		return await (loading.get(workspace) ?? load(workspace))
	} catch {
		return undefined
	}
}

const names: Record<string, string> = $state({})
const namesAsked = new Set<string>()

/**
 * The name of `username` where the Git model's screens show a person: in a workspace with the
 * model on, or in one of its forks. Elsewhere, and until the name is read, the username.
 */
export function personNameIn(workspace: string | undefined, username: string): string {
	const state = gitModelState(workspace)
	if (!workspace || !username || !(state?.enabled || state?.fork)) return username
	const key = `${workspace}/${username}`
	if (!namesAsked.has(key)) {
		namesAsked.add(key)
		UserService.whois({ workspace, username }).then(
			(u) => {
				if (u.name?.trim()) names[key] = u.name.trim()
			},
			() => {}
		)
	}
	return names[key] ?? username
}

/** A page of the GitHub repository behind `state`: `pull/12`, `commit/<sha>`, `tree/<branch>`. */
export function repositoryUrl(state: GitModelState | undefined, page: string): string | undefined {
	const repo = state?.repository
	return repo ? `https://github.com/${repo.owner}/${repo.repo}/${page}` : undefined
}

/** Reads `workspace` again, after the model was turned on or off there. */
export function refreshGitModel(workspace: string): Promise<GitModelState> {
	return load(workspace)
}

const pushes: Record<string, GitModelPush[]> = $state({})
const pushWatchers = new Map<string, () => void>()
const PUSH_POLL_MS = 4000

async function loadPushes(workspace: string): Promise<void> {
	try {
		pushes[workspace] = await GitModelService.listGitModelPushes({ workspace, limit: 50 })
	} catch {
		// Kept as last read: the next poll tries again.
	}
}

/**
 * The deploys of the fork `workspace`, latest first, kept fresh while something on the page
 * reads them: a deploy becomes a push a few seconds later, and a failed one is retried by the
 * server on its own.
 */
export function gitModelPushes(workspace: string | undefined): GitModelPush[] | undefined {
	if (!workspace) return undefined
	let watch = pushWatchers.get(workspace)
	if (!watch) {
		watch = createSubscriber(() => {
			loadPushes(workspace)
			const timer = setInterval(() => loadPushes(workspace), PUSH_POLL_MS)
			return () => clearInterval(timer)
		})
		pushWatchers.set(workspace, watch)
	}
	watch()
	return pushes[workspace]
}

export type BranchSaveState =
	| { kind: 'none' }
	| { kind: 'saving' }
	| { kind: 'saved'; sha: string }
	| { kind: 'failed'; error: string; failed: GitModelPush[] }

/** Whether every deploy of the fork is a commit on its branch, and its last commit. */
export function branchSaveState(list: GitModelPush[] | undefined): BranchSaveState {
	if (!list?.length) return { kind: 'none' }
	const failed = list.filter((p) => p.state === 'failed')
	if (failed.length) {
		return {
			kind: 'failed',
			error: failed[0].error ?? 'This deploy could not be saved to Git.',
			failed
		}
	}
	if (list.some((p) => p.state === 'pending')) return { kind: 'saving' }
	const sha = list.find((p) => p.sha)?.sha
	return sha ? { kind: 'saved', sha } : { kind: 'none' }
}

/** The latest deploy of `path` when it is not saved to Git. */
export function unsavedPushOf(
	list: GitModelPush[] | undefined,
	path: string | undefined
): GitModelPush | undefined {
	if (!path) return undefined
	const last = list?.find((p) => p.items.some((i) => i.path === path))
	return last?.state === 'failed' ? last : undefined
}

const DEPLOY_PUSH_WAIT_MS = 30000
const deploysAwaitingPush: Record<string, { at: number; lastPushId: string | undefined }> = $state(
	{}
)

/** Call when a deploy in the fork `workspace` succeeded: its push is written a few seconds later. */
export function noteGitModelDeploy(workspace: string): void {
	deploysAwaitingPush[workspace] = { at: Date.now(), lastPushId: pushes[workspace]?.[0]?.id }
	setTimeout(() => loadPushes(workspace), 1500)
}

/** Whether a deploy noted by `noteGitModelDeploy` has no push in the list yet. */
export function deployAwaitingPush(workspace: string, list: GitModelPush[] | undefined): boolean {
	const d = deploysAwaitingPush[workspace]
	return !!d && list?.[0]?.id === d.lastPushId && Date.now() - d.at < DEPLOY_PUSH_WAIT_MS
}

/** Pushes again the failed deploys `failed` (one request per push job they share). */
export async function retryGitModelPushes(
	workspace: string,
	failed: GitModelPush[]
): Promise<void> {
	const seen = new Set<string>()
	const firsts = failed.filter((p) => {
		const key = p.job_id ?? p.id
		if (seen.has(key)) return false
		seen.add(key)
		return true
	})
	try {
		await Promise.all(firsts.map((p) => GitModelService.retryGitModelPush({ workspace, id: p.id })))
	} finally {
		await loadPushes(workspace)
	}
}

/** Lowercase words joined by `-`, cut at `max` characters on a word boundary. */
function slug(text: string, max: number): string {
	let out = ''
	for (const word of text.toLowerCase().split(/[^a-z0-9]+/)) {
		if (!word) continue
		const sep = out ? 1 : 0
		if (out.length + sep + word.length > max) {
			if (!out) out = word.slice(0, max)
			break
		}
		out += (sep ? '-' : '') + word
	}
	return out
}

/** The branch the server creates for `title`, before a taken name gets a `-2` suffix. */
export function forkBranchName(username: string, title: string): string {
	const owner = slug(username, 39).replace(/-/g, '') || 'user'
	return `${owner}/${slug(title, 60)}`
}
