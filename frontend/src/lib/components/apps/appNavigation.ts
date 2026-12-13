import { parseHttpUrl } from '$lib/navigationTarget'

/** Same-origin pages a sandboxed app may send its viewer to: app views. */
export const APP_VIEW_PREFIXES = ['/apps/get/', '/apps_raw/get/', '/a/', '/public/']

/** Where a sandboxed app's navigation request may take its viewer, or undefined. */
export function appNavigationTarget(href: string, origin: string): URL | undefined {
	if (!href.startsWith('/') && !/^https?:\/\//i.test(href)) return undefined
	if (href.startsWith('//') || href.startsWith('/\\')) return undefined
	let url: URL | undefined
	try {
		url = parseHttpUrl(new URL(href, origin).href)
	} catch {
		return undefined
	}
	if (!url || url.origin !== origin) return url
	// The parsed pathname has its dot segments resolved, so `/apps/get/../edit` is `/apps/edit`.
	return APP_VIEW_PREFIXES.some((p) => url.pathname.startsWith(p)) ? url : undefined
}
