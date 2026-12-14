/**
 * Rendered markdown and sanitised html results are written by any member and shown to whoever
 * opens them. A subresource there (an image, a video poster, an SVG `<image>`, a CSS `url()`) is
 * requested by the viewer's browser with the viewer's session cookie, so it must not name an API
 * route of this instance that acts on a GET: one that starts a run, resumes or cancels a flow,
 * records a capture, serves an HTTP route, or touches the session or an OAuth connection. Other
 * API addresses (file previews, result renders) only read, and the page cannot read what they
 * return, so they are kept. The server refuses such runs too; this keeps the request from being
 * sent at all.
 *
 * The address is resolved the way the browser will resolve it: relative to the page, with `\`
 * read as `/` and `.`/`..` segments, encoded or not, folded away.
 */
const ACTING_API_PATHS = [
	/^\/api\/w\/[^/]+\/jobs\/run/i,
	/^\/api\/w\/[^/]+\/jobs_u\/(resume|cancel)\//i,
	/^\/api\/w\/[^/]+\/capture_u\//i,
	/^\/api\/w\/[^/]+\/oauth\//i,
	/^\/api\/r\//i,
	/^\/api\/(auth|users)\/logout/i,
	/^\/api\/users\/refresh_token/i,
	/^\/api\/oauth\//i,
	/^\/api\/mcp\/oauth\//i
]

function decodedPath(pathname: string): string {
	try {
		return decodeURIComponent(pathname)
	} catch {
		return pathname
	}
}

/** Whether `value`, used as a subresource address on a page at `base`, reaches an API route of
 * this instance that acts on a GET. */
export function isActingInstanceApiUrl(value: string, base: string): boolean {
	let url: URL
	let page: URL
	try {
		page = new URL(base)
		url = new URL(value.trim(), page)
	} catch {
		return false
	}
	if (url.origin !== page.origin) return false
	// An encoded `/` or `.` the server decodes is folded once more, and the result checked too.
	const paths = [url.pathname]
	try {
		paths.push(new URL(decodedPath(url.pathname).replace(/\\/g, '/'), page).pathname)
	} catch {}
	return paths.some((p) => ACTING_API_PATHS.some((re) => re.test(decodedPath(p))))
}

/** Whether a `srcset` value names such an address in any of its candidates. */
export function srcsetHasActingApiUrl(value: string, base: string): boolean {
	return value
		.split(',')
		.map((candidate) => candidate.trim().split(/\s+/)[0])
		.some((url) => !!url && isActingInstanceApiUrl(url, base))
}

/** Whether CSS text loads such an address through `url(...)` or `@import`. */
export function cssHasActingApiUrl(css: string, base: string): boolean {
	const refs = [
		...css.matchAll(/url\(\s*(['"]?)(.*?)\1\s*\)/gi),
		...css.matchAll(/@import\s+(['"])(.*?)\1/gi)
	]
	return refs.some((m) => isActingInstanceApiUrl(m[2].replace(/\\(.)/g, '$1'), base))
}

/** Attributes whose value the browser fetches on render, whatever the element. */
export const SUBRESOURCE_ATTRIBUTES = ['src', 'poster', 'data', 'background', 'xlink:href'] as const

/** Shown in place of an image whose address was dropped, so it does not fail silently. */
export const DROPPED_IMAGE_TEXT =
	'[image not loaded: it points to an action of this instance, not to a file]'
