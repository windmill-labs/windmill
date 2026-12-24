import { tick } from 'svelte'
import { interceptNav } from '$lib/components/details/interceptNav'
import { sendUserToast } from '$lib/toast'
import { gitModelState, gitModelStateReady, type GitModelState } from './gitModel.svelte'

/** Whether Edit on an item of this workspace starts a fork rather than opening the editor. */
export function editsInFork(state: GitModelState | undefined): boolean {
	return !!state?.enabled && !state.fork
}

/** Whether the workspace is live under the model or one of its forks. */
export function gitModelOn(state: GitModelState | undefined): boolean {
	return !!state?.enabled || !!state?.fork
}

/** What the Edit button says and explains where Edit starts a fork. */
export const EDIT_IN_FORK_LABEL = 'Edit a copy'
export const EDIT_IN_FORK_TOOLTIP =
	'Your changes go in a fork, your own copy of this workspace. What runs in live does not change until a reviewer merges your review.'

/** Query parameter of an item's page that opens its Edit dialog on arrival. */
export const EDIT_IN_FORK_PARAM = 'edit'

/**
 * Where an Edit link points. Where Edit starts a fork it is the item's own page, which opens
 * the fork dialog on arrival, so a new-tab click or a list row takes the same path as Edit.
 */
export function gitModelEditHref(
	workspace: string | undefined,
	kind: 'flow' | 'script',
	path: string,
	liveEditorUrl: string
): string {
	if (!workspace || !editsInFork(gitModelState(workspace))) return liveEditorUrl
	return `/${kind === 'flow' ? 'flows' : 'scripts'}/get/${path}?workspace=${encodeURIComponent(workspace)}&${EDIT_IN_FORK_PARAM}=fork`
}

/**
 * Opens the fork dialog when the page was reached through {@link gitModelEditHref}, then drops
 * the parameter so a reload does not open it again.
 */
export async function openForkDialogIfAsked(
	workspace: string | undefined,
	searchParams: URLSearchParams | undefined,
	openForkDialog: () => void
): Promise<void> {
	if (!workspace || searchParams?.get(EDIT_IN_FORK_PARAM) !== 'fork') return
	const state = await gitModelStateReady(workspace)
	if (!editsInFork(state)) return
	const url = new URL(window.location.href)
	if (url.searchParams.get(EDIT_IN_FORK_PARAM) === 'fork') {
		url.searchParams.delete(EDIT_IN_FORK_PARAM)
		history.replaceState(history.state, '', url)
	}
	await tick()
	openForkDialog()
}

/**
 * The click handler of an Edit link whose `href` is the live editor `url`. With the model
 * off it behaves as the plain link; with it on, any click (a new-tab one included) opens the
 * fork dialog in place. A state not yet read is waited for; when the server still does not
 * answer, the editor opens, so a failed read never blocks editing.
 */
export function gitModelEditClick(
	workspace: string | undefined,
	url: string,
	onNavigate: (url: string) => void | Promise<void>,
	openForkDialog: () => void
): (e?: Event) => void {
	const plain = interceptNav(onNavigate, url)
	return (e?: Event) => {
		if (!workspace) return plain(e)
		const state = gitModelState(workspace)
		if (state && !editsInFork(state)) return plain(e)
		e?.preventDefault()
		if (state) return openForkDialog()
		void (async () => {
			const answer = await gitModelStateReady(workspace)
			if (!answer) {
				sendUserToast(
					'Could not check whether edits here go through a fork: opening the editor',
					true
				)
				await onNavigate(url)
			} else if (editsInFork(answer)) {
				await tick()
				openForkDialog()
			} else {
				await onNavigate(url)
			}
		})()
	}
}
