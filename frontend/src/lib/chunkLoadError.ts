// Chromium, Firefox, Safari, then Vite's CSS preload.
const MESSAGES = [
	'Failed to fetch dynamically imported',
	'error loading dynamically imported module',
	'Importing a module script failed',
	'Unable to preload CSS'
]

/** Whether this is the browser failing to load one of the app's own files. */
export function isChunkLoadError(message: unknown): boolean {
	return typeof message === 'string' && MESSAGES.some((m) => message.startsWith(m))
}
