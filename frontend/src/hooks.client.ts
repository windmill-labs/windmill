import type { HandleClientError } from '@sveltejs/kit'
import { get } from 'svelte/store'
import { navigating } from '$app/state'
import { isChunkLoadError } from '$lib/chunkLoadError'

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
	if (import.meta.env.PROD && takeAttempt()) {
		const target = event.url.href
		const navigation = navigating.to !== null
		await new Promise((resolve) => setTimeout(resolve, RETRY_AFTER_MS))
		// The user may have gone elsewhere meanwhile.
		if (!navigation || navigating.to?.url.href === target) {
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

// Sign-in picks a workspace in memory only: the page being opened is what stores it. Imported
// here so that the public app routes don't load the stores.
async function keepWorkspace(): Promise<void> {
	// A same-origin frame shares the tab's sessionStorage, and may show another workspace.
	if (window.self !== window.top) return
	try {
		const { workspaceStore } = await import('$lib/stores')
		const workspace = get(workspaceStore)
		if (workspace) sessionStorage.setItem('workspace', workspace)
	} catch {}
}

function takeAttempt(): boolean {
	try {
		const [count, at] = (sessionStorage.getItem(ATTEMPTS_KEY) ?? '0 0').split(' ').map(Number)
		const made = Date.now() - at < FORGET_AFTER_MS ? count : 0
		if (made >= MAX_ATTEMPTS) return false
		sessionStorage.setItem(ATTEMPTS_KEY, `${made + 1} ${Date.now()}`)
		return true
	} catch {
		// Without storage nothing would bound the reloads.
		return false
	}
}
