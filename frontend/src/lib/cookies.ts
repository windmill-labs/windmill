/**
 * Reads the value of a cookie by name.
 * @param {string} name - The name of the cookie to retrieve.
 * @returns {string | undefined} The cookie value, or undefined if not found.
 */
export function getCookie(name: string): string | undefined {
	const match = document.cookie.match(
		new RegExp('(?:^|; )' + name.replace(/([.$?*|{}()\[\]\\\/\+^])/g, '\\$1') + '=([^;]*)')
	)
	return match ? decodeURIComponent(match[1]) : undefined
}

// this only check the last 2 segments to work for popup on shared top-domain
export function sameTopDomainOrigin(origin: string | null, desktopOrigin: string): boolean {
	if (origin == null) {
		return false
	}
	const getLastTwoSegments = (url: string) => {
		const parts = url.split('.')
		return parts.length >= 2 ? parts.slice(-2).join('.') : url
	}
	if (origin.includes('.') && desktopOrigin.includes('.')) {
		return getLastTwoSegments(origin) === getLastTwoSegments(desktopOrigin)
	} else {
		return origin === desktopOrigin
	}
}

/**
 * Whether a connect popup's result may come from `origin`. The provider returns it to the
 * instance's base URL, which can be this host on another scheme or port (a proxy, a dev server)
 * or another host of this domain (a public app domain sharing `COOKIE_DOMAIN`, at any depth).
 * Domains compare by their last two labels, as `sameTopDomainOrigin` does, but only for named
 * hosts: two IP addresses ending in the same two numbers are different machines.
 */
export function connectResultOrigin(origin: string | null, ownOrigin: string): boolean {
	if (origin == null) return false
	if (origin === ownOrigin) return true
	let a: URL, b: URL
	try {
		a = new URL(origin)
		b = new URL(ownOrigin)
	} catch {
		return false
	}
	const web = (u: URL) => u.protocol === 'http:' || u.protocol === 'https:'
	if (!web(a) || !web(b)) return false
	const ha = a.hostname.toLowerCase()
	const hb = b.hostname.toLowerCase()
	if (ha === hb) return true
	const named = (h: string) => h.includes('.') && !/^[\d.]+$/.test(h) && !h.includes(':')
	if (!named(ha) || !named(hb)) return false
	const lastTwo = (h: string) => h.split('.').slice(-2).join('.')
	return lastTwo(ha) === lastTwo(hb)
}
