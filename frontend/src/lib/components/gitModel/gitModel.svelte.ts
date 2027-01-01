import { GitModelService, type GetGitModelResponse } from '$lib/gen'

export type GitModelState = GetGitModelResponse

const OFF: GitModelState = { enabled: false, repository: null, fork: null }

const states: Record<string, GitModelState> = $state({})
const loading = new Map<string, Promise<GitModelState>>()

function load(workspace: string): Promise<GitModelState> {
	const pending = GitModelService.getGitModel({ workspace })
		.catch(() => OFF)
		.then((state) => {
			states[workspace] = state
			loading.delete(workspace)
			return state
		})
	loading.set(workspace, pending)
	return pending
}

/**
 * The Git model state of `workspace`, read once per workspace and shared by every reader.
 * Undefined until the first answer lands.
 */
export function gitModelState(workspace: string | undefined): GitModelState | undefined {
	if (!workspace) return undefined
	const state = states[workspace]
	if (!state && !loading.has(workspace)) load(workspace)
	return state
}

/** Reads `workspace` again, after the model was turned on or off there. */
export function refreshGitModel(workspace: string): Promise<GitModelState> {
	return load(workspace)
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
