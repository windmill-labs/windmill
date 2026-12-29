import type { HandleClientError } from '@sveltejs/kit'
import { get } from 'svelte/store'
import { navigating, page } from '$app/state'
import { isChunkLoadError } from '$lib/chunkLoadError'
import { hasPendingHandoff } from '$lib/handoffStore'

const ATTEMPTS_KEY = 'wm-page-load-attempts'
const MAX_ATTEMPTS = 6
// Long enough for a proxy's per-second rate limit to let requests through again.
const RETRY_AFTER_MS = 1000
const FORGET_AFTER_MS = 30_000

// A page asks for all its files at once, which a reverse proxy's rate limit can refuse in part.
// What did load is cached, so each new attempt asks for less.
export const handleError: HandleClientError = async ({ error, event, message }) => {
	console.error(error)
	if (!isChunkLoadError((error as Error | undefined)?.message)) return { message }
	// Only editors receive a handoff: one never picked up must not stop other pages' retries.
	if (/\/(add|edit)(\/|$)/.test(event.route.id ?? '') && hasPendingHandoff()) {
		return { message: 'Part of the page failed to load. Go back and try again in a few seconds.' }
	}
	const target = event.url.href
	if (import.meta.env.PROD && isOpening(target) && takeAttempt(target)) {
		await new Promise((resolve) => setTimeout(resolve, RETRY_AFTER_MS))
		if (isOpening(target)) {
			if (target === location.href) location.reload()
			else {
				if (event.route.id?.startsWith('/(root)/(logged)')) await keepWorkspace()
				location.href = target
			}
		}
		// SvelteKit draws its error page once this settles.
		return new Promise(() => {})
	}
	return { message: 'Part of the page failed to load. Wait a few seconds, then reload it.' }
}

// SvelteKit reports a failed page even after the user went elsewhere. Until a first page shows,
// there is no elsewhere, and a redirect from `load` leaves the URL first asked for in place.
function isOpening(target: string): boolean {
	if (navigating.to) return navigating.to.url.href === target
	return page.route.id === null || location.href === target
}

// Sign-in picks a workspace in memory only: the page being opened is what stores it. Imported
// here so that the public app routes don't load the stores.
async function keepWorkspace(): Promise<void> {
	try {
		const { workspaceStore } = await import('$lib/stores')
		const workspace = get(workspaceStore)
		if (workspace) sessionStorage.setItem('workspace', workspace)
	} catch {}
}

// The error page's own file can be refused too, which reports the same page again.
let gaveUpOn: string | undefined

function takeAttempt(target: string): boolean {
	// A same-origin frame shares the tab's sessionStorage, and the sandboxed app viewer would lose
	// its proxy's cookie by reloading.
	if (window.self !== window.top) return false
	if (gaveUpOn === target) return false
	try {
		// `app.html` replaces blocked storage with one that a reload empties: nothing would bound
		// the reloads.
		if ('__hydrate' in sessionStorage) return false
		const last = JSON.parse(sessionStorage.getItem(ATTEMPTS_KEY) ?? 'null')
		const recent = last?.target === target && Date.now() - last.at < FORGET_AFTER_MS
		const made = recent ? last.count : 0
		if (made >= MAX_ATTEMPTS) {
			// The user's own reload starts over.
			gaveUpOn = target
			sessionStorage.removeItem(ATTEMPTS_KEY)
			return false
		}
		sessionStorage.setItem(
			ATTEMPTS_KEY,
			JSON.stringify({ target, count: made + 1, at: Date.now() })
		)
		return true
	} catch {
		return false
	}
}
