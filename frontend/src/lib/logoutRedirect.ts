import { get } from 'svelte/store'
import { hubBaseUrlStore } from './stores'
import { hasControlChar, isBackendApiPath, toSameOriginRelativePath } from './navigationTarget'

export {
	isBackendApiPath,
	isSameOriginBackendUrl,
	parseHttpUrl,
	toSameOriginRelativePath
} from './navigationTarget'

export function isValidLogoutRedirect(url: string): boolean {
	if (url.startsWith('/') && !url.startsWith('//')) {
		return toSameOriginRelativePath(url) !== null
	}
	try {
		const parsed = new URL(url)
		// Before any host check: `javascript://windmill.dev/%0a…` has hostname `windmill.dev`.
		if (parsed.protocol !== 'http:' && parsed.protocol !== 'https:') return false
		if (isBackendApiPath(parsed.pathname)) return false
		// Same-origin absolute URLs are always safe: the user can only be sent
		// back to the site they're already on, which is never an open redirect.
		// Mirrors toSameOriginRelativePath()'s same-origin handling, and lets a
		// self-hosted instance redirect back to its own app after OAuth login.
		if (typeof window !== 'undefined' && parsed.origin === window.location.origin) {
			return true
		}
		const host = parsed.hostname
		if (host === 'windmill.dev' || host.endsWith('.windmill.dev')) {
			return true
		}
		const hubBaseUrl = get(hubBaseUrlStore)
		try {
			const hubHost = new URL(hubBaseUrl).hostname
			if (host === hubHost) {
				return true
			}
		} catch {}
	} catch {}
	return false
}

/**
 * Reduces a post-login `rd` to a target the app may navigate to: a same-origin relative path
 * (as {@link toSameOriginRelativePath}), or an absolute http(s) URL {@link isValidLogoutRedirect}
 * accepts, kept as is for `window.location`. Anything else is `null`, never the raw value:
 * a refused relative path handed on to `goto` would still be navigated to.
 */
export function toRedirectTarget(rd: string | null | undefined): string | null {
	const relative = toSameOriginRelativePath(rd)
	if (relative) return relative
	if (!rd || !(rd.startsWith('http://') || rd.startsWith('https://')) || hasControlChar(rd))
		return null
	return isValidLogoutRedirect(rd) ? rd : null
}
