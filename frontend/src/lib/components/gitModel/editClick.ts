import { tick } from 'svelte'
import { interceptNav } from '$lib/components/details/interceptNav'
import { sendUserToast } from '$lib/toast'
import { gitModelState, gitModelStateReady, type GitModelState } from './gitModel.svelte'

/** Whether Edit on an item of this workspace starts a fork rather than opening the editor. */
export function editsInFork(state: GitModelState | undefined): boolean {
	return !!state?.enabled && !state.fork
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
