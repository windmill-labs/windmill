/**
 * Rendered markdown and sanitised html results are written by any member and shown to whoever
 * opens them. A subresource there (an image, a video poster, an SVG `<image>`, a CSS `url()`) is
 * requested by the viewer's browser with the viewer's session cookie, so it must not name an API
 * route of this instance. The only API addresses kept are the read-only file previews that
 * markdown legitimately embeds (an S3 image of the workspace).
 *
 * The address is resolved the way the browser will resolve it: relative to the page, with `\`
 * read as `/` and `.`/`..` segments, encoded or not, folded away.
 */
const KEPT_API_PATHS = [
	/^\/api\/w\/[^/]+\/job_helpers\/(load_image_preview|download_s3_file)$/,
	/^\/api\/w\/[^/]+\/apps_u\/download_s3_file\/.+$/
]

function decodedPath(pathname: string): string {
	try {
		return decodeURIComponent(pathname)
	} catch {
		return pathname
	}
}

/** Whether `value`, used as a subresource address on a page at `base`, reaches this instance's API. */
export function isInstanceApiSubresource(value: string, base: string): boolean {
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
	const isApi = paths.some((p) => /^\/api(\/|$)/i.test(decodedPath(p)))
	if (!isApi) return false
	return !paths.every((p) => KEPT_API_PATHS.some((re) => re.test(p)))
}

/** Whether a `srcset` value names an API address of this instance in any of its candidates. */
export function srcsetHasInstanceApiUrl(value: string, base: string): boolean {
	return value
		.split(',')
		.map((candidate) => candidate.trim().split(/\s+/)[0])
		.some((url) => !!url && isInstanceApiSubresource(url, base))
}

/** Whether CSS text loads an API address of this instance through `url(...)` or `@import`. */
export function cssHasInstanceApiUrl(css: string, base: string): boolean {
	const refs = [
		...css.matchAll(/url\(\s*(['"]?)(.*?)\1\s*\)/gi),
		...css.matchAll(/@import\s+(['"])(.*?)\1/gi)
	]
	return refs.some((m) => isInstanceApiSubresource(m[2].replace(/\\(.)/g, '$1'), base))
}

/** Attributes whose value the browser fetches on render, whatever the element. */
export const SUBRESOURCE_ATTRIBUTES = ['src', 'poster', 'data', 'background', 'xlink:href'] as const
