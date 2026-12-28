import { onMount } from 'svelte'
import { beforeNavigate } from '$app/navigation'
import { version } from '$app/environment'

// A reverse proxy's rate limit counts these requests: Home's files asked for at once are what
// makes it refuse some, and the page then fails to open.
const BATCH = 6
const BATCH_EVERY_MS = 100
const REFUSED_PAUSE_MS = 1000
const MAX_REFUSALS = 5

const PROGRESS_KEY = 'wm-home-preload'

/**
 * Puts Home's files in the browser cache a few at a time while the user signs in or picks a
 * workspace. Called by each page on the way: a single sign-on leaves the first for the provider
 * and comes back on another, which goes on where the first stopped.
 */
export function usePreloadHome(): void {
	let stopped = false
	// The navigation loads what is left itself.
	beforeNavigate(() => {
		stopped = true
	})
	onMount(() => {
		preload(() => stopped).catch(() => {})
		return () => {
			stopped = true
		}
	})
}

async function preload(stopped: () => boolean): Promise<void> {
	if ((navigator as { connection?: { saveData?: boolean } }).connection?.saveData) return
	// Written by the build (`emitHomeFiles` in vite.config.js); the dev server has none.
	const res = await fetch(`/_app/home-files.json?v=${encodeURIComponent(version)}`)
	if (!res.ok) return
	const files: string[] = await res.json()
	const [savedVersion, savedCount] = (sessionStorage.getItem(PROGRESS_KEY) ?? '').split(' ')
	let done = savedVersion === version ? Number(savedCount) : 0
	let refusals = 0
	while (done < files.length && !stopped()) {
		const pause = sleep(BATCH_EVERY_MS)
		const loaded = await Promise.all(files.slice(done, done + BATCH).map(cache))
		if (loaded.includes(false)) {
			if (++refusals > MAX_REFUSALS) return
			await sleep(REFUSED_PAUSE_MS)
			continue
		}
		done += BATCH
		sessionStorage.setItem(PROGRESS_KEY, `${version} ${done}`)
		await pause
	}
}

const sleep = (ms: number) => new Promise((resolve) => setTimeout(resolve, ms))

async function cache(file: string): Promise<boolean> {
	const res = await fetch(`/${file}`, { priority: 'low' })
	// The browser caches a response once its body has been read.
	await res.arrayBuffer()
	return res.ok
}
