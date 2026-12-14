/**
 * Rendered markdown and sanitised html results are written by any member and shown to whoever
 * opens them. A subresource there (an image, a video poster, an SVG `<image>`, a CSS `url()`) is
 * requested by the viewer's browser with the viewer's session cookie, so it must not name an API
 * route of this instance that acts on a GET: one that starts a run, resumes or cancels a flow,
 * records a capture, serves an HTTP route, or touches the session or an OAuth connection. Other
 * API addresses (file previews, result renders) only read, and the page cannot read what they
 * return, so they are kept. A link to such a route acts on one click as the viewer too, so it
 * is kept only where the click lands on a page that asks first (see `actingLinkTarget`), and is
 * otherwise left as its text.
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

/** CSS text with its escapes resolved: `\2f ` and `\00002F` are `/`, `\/` is `/`. */
function unescapeCss(css: string): string {
	return css.replace(/\\(?:([0-9a-fA-F]{1,6})[ \t\n\r\f]?|([^\n]))/g, (_, hex, char) => {
		if (hex) {
			const code = parseInt(hex, 16)
			return code > 0 && code <= 0x10ffff ? String.fromCodePoint(code) : '\uFFFD'
		}
		return char
	})
}

/** Whether CSS text, or an attribute value read as CSS (an SVG `filter`, `mask`, `fill`, …),
 * loads such an address: through `url(...)`, or a string in `@import`, `image-set(...)` or any
 * other function taking one. */
export function cssHasActingApiUrl(css: string, base: string): boolean {
	const text = unescapeCss(css)
	const refs = [
		...[...text.matchAll(/url\(\s*(['"]?)(.*?)\1\s*\)/gi)].map((m) => m[2]),
		...[...text.matchAll(/(['"])(.*?)\1/g)].map((m) => m[2])
	]
	return refs.some((ref) => isActingInstanceApiUrl(ref, base))
}

/** Attributes whose value the browser fetches on render, whatever the element. */
export const SUBRESOURCE_ATTRIBUTES = ['src', 'poster', 'data', 'background', 'xlink:href'] as const

/** The title of a link whose address was dropped, which is left as its text. The address is
 * kept in the title, so it can still be opened deliberately: a run asks first. */
const RUN_PATH = /^\/api\/w\/[^/]+\/jobs\/run[^/]*\//i
const APPROVAL_PATH = /^\/api\/w\/([^/]+)\/jobs_u\/(?:resume|cancel)\/([^/]+)\/([^/]+)\/([^/]+)\/?$/i

/** What a link in rendered content to an acting route (`isActingInstanceApiUrl`) becomes:
 * - a run keeps its address: the server answers a run opened as a page with a page that names
 *   it and runs it only when the user presses Run, so `reload` skips the client router;
 * - an approval or cancel link of a suspended flow opens the approval page, whose buttons act;
 * - anything else keeps no address, and `title` says why. */
export function actingLinkTarget(
	value: string,
	base: string
): { href?: string; reload?: boolean; title?: string } {
	let url: URL
	try {
		url = new URL(value.trim(), base)
	} catch {
		return { title: droppedLinkTitle(value) }
	}
	if (RUN_PATH.test(url.pathname)) {
		return { href: url.pathname + url.search + url.hash, reload: true }
	}
	const approval = url.pathname.match(APPROVAL_PATH)
	if (approval) {
		const [, workspace, job, resume, secret] = approval
		const approver = url.searchParams.get('approver')
		const query = approver ? `?approver=${encodeURIComponent(approver)}` : ''
		return { href: `/approve/${workspace}/${job}/${resume}/${secret}${query}` }
	}
	return { title: droppedLinkTitle(value) }
}

/** Whether a form posting to `action` on a page at `base` goes to another site, which the
 * viewer's session does not reach. */
export function isOtherSiteAddress(action: string, base: string): boolean {
	try {
		const url = new URL(action.trim(), base)
		return /^https?:$/.test(url.protocol) && url.origin !== new URL(base).origin
	} catch {
		return false
	}
}

export function droppedLinkTitle(href: string): string {
	return `Not a link: it would act on this instance (${href})`
}

/** Shown in place of an image whose address was dropped, so it does not fail silently. */
export const DROPPED_IMAGE_TEXT =
	'[image not loaded: it points to an action of this instance, not to a file]'
