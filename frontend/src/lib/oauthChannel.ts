import { randomSecret } from '$lib/utils/uuid'

/**
 * Hands an OAuth popup's result back to the window that opened it when the popup has lost
 * `window.opener` (a provider page sending `Cross-Origin-Opener-Policy` severs it). The opener
 * names a `BroadcastChannel` with a nonce it passes to the connect route; the server carries it
 * to the callback, which posts there. A broadcast reaches only same-origin windows listening at
 * that moment and is never stored, so a result nobody waits for is gone.
 */
const PREFIX = 'wm-oauth-result-'
const CHANNEL_ID = /^[A-Za-z0-9-]{8,64}$/

/** Workspace-app connects build their URL server-side and cannot carry a nonce. */
export const NATIVE_OAUTH_CHANNEL = 'native-connect'

/**
 * Where a failed resource connect answers when it cannot name its channel: the server returns
 * the channel only with a success. Every window waiting on a resource connect listens here
 * too; only `{ type: 'error' }` is sent on it.
 */
export const CONNECT_ERROR_CHANNEL = 'connect-error'

export function newOAuthChannel(): string {
	return randomSecret(16)
}

export function listenOAuthChannel(id: string, onMessage: (data: any) => void): () => void {
	if (typeof BroadcastChannel === 'undefined') return () => {}
	const channel = new BroadcastChannel(PREFIX + id)
	channel.onmessage = (e) => {
		if (!e.data || !('result' in e.data)) return
		channel.postMessage({ received: true })
		onMessage(e.data.result)
	}
	return () => channel.close()
}

/**
 * Whether a listener took the message. A broadcast reports nothing about who heard it, so the
 * listener answers; without that answer the callback would close and drop the result unseen.
 * `mcp_oauth_ee.rs` speaks the same `{ result }` / `{ received }` protocol.
 */
export function sendOAuthChannel(
	id: string | null | undefined,
	message: unknown,
	timeoutMs = 2000
): Promise<boolean> {
	if (!id || !CHANNEL_ID.test(id) || typeof BroadcastChannel === 'undefined') {
		return Promise.resolve(false)
	}
	const channel = new BroadcastChannel(PREFIX + id)
	return new Promise((resolve) => {
		const done = (received: boolean) => {
			clearTimeout(timer)
			channel.close()
			resolve(received)
		}
		const timer = setTimeout(() => done(false), timeoutMs)
		channel.onmessage = (e) => {
			if (e.data?.received === true) done(true)
		}
		channel.postMessage({ result: message })
	})
}

/**
 * Posts to `window.opener` when the message can reach it: an opener on this origin, or one on
 * `openerOrigin`, the origin the server confirmed when the connect started (the callback runs
 * on the base URL, which can differ from where Windmill was opened). False when neither holds,
 * since a message to any other target origin is dropped without an error.
 */
export function postToOpener(message: unknown, openerOrigin?: string | null): boolean {
	const opener = window.opener as Window | null
	if (!opener || opener.closed) return false
	let sameOrigin = false
	try {
		sameOrigin = opener.location.origin === window.location.origin
	} catch {}
	const target = sameOrigin ? window.location.origin : openerOrigin
	if (!target) return false
	opener.postMessage(message, target)
	return true
}

/**
 * Tells the opener a connect failed when `postToOpener` cannot reach it: a failure never
 * returns the confirmed opener origin, and an opener left unaware stays on its waiting step.
 * Only `{ type: 'error' }` may take this path; it carries no credentials.
 */
export function postErrorToOpener(message: { type: 'error'; error: string }): boolean {
	const opener = window.opener as Window | null
	if (!opener || opener.closed) return false
	opener.postMessage({ type: 'error', error: message.error }, '*')
	return true
}

/** Results earlier versions left in localStorage when a popup had no opener. */
export function clearStoredOAuthResults() {
	try {
		localStorage.removeItem('oauth-callback')
		localStorage.removeItem('mcp-oauth-callback')
	} catch {}
}
