import { getLocalSetting, storeLocalSetting } from '$lib/utils'

const OPEN_KEY = 'session-panel-open'

/** Narrower than this, the chat column has no room to give the panel a column of its own:
 * it is then drawn over the transcript, and starts closed. */
export const SESSION_PANEL_DOCK_MIN_PX = 1100

let dockedOpen = $state(getLocalSetting(OPEN_KEY) !== 'false')

/** Whether the docked panel is open: one choice for every session, kept across reloads. */
export const sessionPanelPreference = {
	get dockedOpen() {
		return dockedOpen
	},
	set dockedOpen(open: boolean) {
		dockedOpen = open
		storeLocalSetting(OPEN_KEY, String(open))
	}
}

/**
 * Draws an element inside `target` instead of where it is written, and hides it while there
 * is no target. The session panel is written where its data lives and shown in the chat
 * column and the page header, whose elements come and go with the route.
 */
export function drawnIn(target: () => HTMLElement | undefined) {
	return (el: HTMLElement) => {
		const into = target()
		// Inline, as the element's own display class would win over `hidden`.
		el.style.display = into ? '' : 'none'
		into?.appendChild(el)
		return () => el.remove()
	}
}
