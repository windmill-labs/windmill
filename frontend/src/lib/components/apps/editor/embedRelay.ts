import { init, parse } from 'es-module-lexer'
import viewerSource from './embedRelayViewer.js?raw'

/**
 * Serves the sandboxed low-code viewer the requests it cannot make itself. A cookie-checking
 * reverse proxy (Google IAP, Cloudflare Access) refuses everything the viewer asks for: from its
 * opaque origin a request is cross-site and carries no cookie. The embedder's own requests carry
 * it. `app.html` asks for this relay, only once a direct request failed.
 *
 * The app's code can send anything on the port, so what is reachable is bounded here: the build's
 * modules and stylesheets, and the API routes a running app uses, under the embed token.
 */
export function serveEmbedRelay(
	port: MessagePort,
	access: { token: () => string | null; workspace: () => string | undefined }
): () => void {
	const inflight = new Map<number, AbortController>()

	async function handle(msg: any, signal: AbortSignal) {
		const id = msg.id
		const req = relayRequest(msg, access.token(), access.workspace())
		if (!req) throw new Error('not a path the app viewer may request')
		const res = await fetch(req.url, { ...req.init, signal })
		if (msg.module) {
			// A login page must not be run as a module.
			if (!res.ok || !res.headers.get('content-type')?.includes('javascript')) {
				throw new Error(`unexpected response: ${res.status}`)
			}
			port.postMessage({ id, parts: await splitModule(await res.text(), req.url) })
			return
		}
		port.postMessage({
			id,
			status: res.status,
			statusText: res.statusText,
			contentType: res.headers.get('content-type')
		})
		const reader = res.body?.getReader()
		for (let r = await reader?.read(); r && !r.done; r = await reader?.read()) {
			port.postMessage({ id, chunk: r.value })
		}
		port.postMessage({ id, end: true })
	}

	port.onmessage = async ({ data }) => {
		if (data?.abort) {
			inflight.get(data.id)?.abort()
			return
		}
		const controller = new AbortController()
		inflight.set(data.id, controller)
		try {
			await handle(data, controller.signal)
		} catch (e) {
			port.postMessage({ id: data.id, error: `Could not relay ${data.url}: ${e}` })
		} finally {
			inflight.delete(data.id)
		}
	}
	port.postMessage(viewerSource)

	return () => {
		port.close()
		inflight.forEach((c) => c.abort())
	}
}

// The routes an embed token is meant for (`app_embed_route_denied` in the backend's scopes.rs), and
// no more: a route that records the request's headers for the app's author to read, as `capture_u`
// does, would give away the cookies sent along.
const WORKSPACE_ROUTES =
	/^(apps_u\/(?!embed_token)|apps\/get\/(p|lite)\/|jobs_u\/(get\w*|completed\/get\w*|queue\/cancel)\/|resources\/(list$|list_names\/|exists\/|type\/)|users\/whoami$|folders\/listnames$)/
const INSTANCE_ROUTES = /^\/api\/(ee_license$|apps_u\/(public_app|guest_entry)_by_custom_path\/)/

/** The request to make for a message of the viewer, or undefined when it may not be made. */
export function relayRequest(
	msg: { url?: unknown; method?: unknown; headers?: unknown; body?: unknown },
	token: string | null,
	workspace: string | undefined,
	origin: string = window.location.origin
): { url: string; init: RequestInit } | undefined {
	let url: URL
	let segments: string[]
	try {
		url = new URL(String(msg.url), origin)
		segments = decodeURIComponent(url.pathname).split(/[/\\]/)
	} catch {
		return undefined
	}
	// An encoded separator or dot segment could leave the prefixes below once a proxy decodes it.
	if (url.origin !== origin || segments.some((s) => s === '..' || s === '.')) return undefined

	const method = String(msg.method ?? 'GET')
	// A redirect is the proxy sending us to its login page.
	// The page's URL can hold a credential, the JWT of a share link.
	const init: RequestInit = { method, redirect: 'error', referrerPolicy: 'no-referrer' }
	if (method === 'GET' && url.pathname.startsWith('/_app/immutable/'))
		return { url: url.href, init }

	const prefix = workspace ? `/api/w/${encodeURIComponent(workspace)}/` : undefined
	const isApi =
		(prefix &&
			url.pathname.startsWith(prefix) &&
			WORKSPACE_ROUTES.test(url.pathname.slice(prefix.length))) ||
		(method === 'GET' && INSTANCE_ROUTES.test(url.pathname))
	if (!isApi || !['GET', 'POST', 'DELETE'].includes(method)) return undefined

	// The proxy's cookie cannot be sent without the viewer's session cookie next to it. The
	// backend ignores that one whenever there is a bearer, valid or not: hence a bearer always,
	// ours and never the app's, and a junk one for a viewer who has no token.
	const headers = new Headers({ Authorization: `Bearer ${token || 'anonymous'}` })
	for (const [name, value] of Array.isArray(msg.headers) ? msg.headers : []) {
		if (name === 'content-type' || name === 'accept') headers.set(name, value)
	}
	return {
		url: url.href,
		init: {
			...init,
			headers,
			credentials: 'same-origin',
			body: method === 'GET' ? undefined : (msg.body as BodyInit | undefined)
		}
	}
}

/** A module's source, cut where the viewer inserts the `blob:` URL of each static import. Such a
 * URL is no base to resolve others against, so dynamic imports go through `__wmImport` with the
 * module's real URL, which `import.meta.url` gives as well. */
export async function splitModule(
	source: string,
	url: string
): Promise<(string | { dep: string })[]> {
	await init
	const parts: (string | { dep: string })[] = []
	let at = 0
	for (const i of parse(source)[0]) {
		if (i.d === -2) {
			parts.push(source.slice(at, i.s), `({url:${JSON.stringify(url)}})`)
			at = i.e
		} else if (i.d >= 0) {
			parts.push(source.slice(at, i.ss), `__wmImport(${JSON.stringify(url)},`)
			at = i.d + 1
		} else {
			parts.push(source.slice(at, i.s), { dep: new URL(i.n!, url).href })
			at = i.e
		}
	}
	parts.push(source.slice(at))
	return parts
}
