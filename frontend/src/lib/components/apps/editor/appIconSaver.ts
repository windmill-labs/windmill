import type { AppIcon } from '$lib/components/apps/appIcon'

export type IconTarget = { workspace: string; path: string }

/** Saves icon edits straight to a deployed app, after a pause: a color input reports every step
 *  of a drag. Each save names the app the edit was made on, and waits for the one before it: the
 *  server keeps whichever lands last, so a slow image upload must not land after a later choice,
 *  and a save queued behind it must not go to the app the page shows by then. */
export function createAppIconSaver(
	save: (target: IconTarget, icon: AppIcon | undefined) => PromiseLike<unknown>,
	onError: (e: unknown) => void,
	delayMs = 500
) {
	let pending:
		| { timer: ReturnType<typeof setTimeout>; icon: AppIcon | undefined; target: IconTarget }
		| undefined
	let saving: Promise<void> = Promise.resolve()

	function flush(): Promise<void> {
		if (!pending) return saving
		const { timer, icon, target } = pending
		clearTimeout(timer)
		pending = undefined
		saving = saving.then(() => Promise.resolve(save(target, icon)).then(() => {}, onError))
		return saving
	}

	return {
		edit(icon: AppIcon | undefined, target: IconTarget) {
			if (pending) clearTimeout(pending.timer)
			pending = { timer: setTimeout(flush, delayMs), icon, target }
		},
		/** Sends a waiting edit now; resolves once every save so far has settled. */
		flush
	}
}
