import { getLocalSetting, storeLocalSetting } from '$lib/utils'

const OPEN_KEY = 'session-panel-open'

/** Narrower than this, the chat column has no room to give the panel a column of its own:
 * it is then drawn over the transcript, and starts closed. */
export const SESSION_PANEL_DOCK_MIN_PX = 1100

// One choice for every session, kept across reloads.
let dockedOpen = $state(getLocalSetting(OPEN_KEY) !== 'false')

/**
 * One session's panel. Several sessions stay mounted at once, the ones not on screen drawn
 * invisibly, and they share the docked panel's open state: only the session on screen may
 * change it, and only it counts as `visible`, which is what anything treating the panel as
 * seen by the user must read.
 */
export class SessionPanelState {
	#floatingOpen = $state(false)
	#docked: () => boolean
	#onScreen: () => boolean
	#hasContent: () => boolean

	constructor(input: {
		/** Whether the chat column has room for the panel beside it. */
		docked: () => boolean
		onScreen: () => boolean
		/** Whether the panel has anything to list; it isn't drawn otherwise. */
		hasContent: () => boolean
	}) {
		this.#docked = input.docked
		this.#onScreen = input.onScreen
		this.#hasContent = input.hasContent
	}

	get floating(): boolean {
		return !this.#docked()
	}

	/** Drawn in its place, on screen or not: what the layout follows. */
	get drawn(): boolean {
		return (this.#docked() ? dockedOpen : this.#floatingOpen) && this.#hasContent()
	}

	/** Drawn, in the session on screen. */
	get visible(): boolean {
		return this.drawn && this.#onScreen()
	}

	setOpen(open: boolean) {
		if (!this.#onScreen()) return
		if (this.#docked()) {
			dockedOpen = open
			storeLocalSetting(OPEN_KEY, String(open))
		} else this.#floatingOpen = open
	}

	toggle() {
		this.setOpen(!this.drawn)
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
