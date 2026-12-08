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

/**
 * Whether `origin` is `ownOrigin`, or a host of the same domain over the same scheme and port:
 * a sibling (`apps.example.com` / `windmill.example.com`, under a parent of at least two
 * labels) or a parent/child (`example.com` / `apps.example.com`). A login popup opened from a
 * public app domain returns through the instance's base URL, which is such a host. IP
 * addresses and single-label hosts only match exactly.
 */
export function sameTopDomainOrigin(origin: string | null, ownOrigin: string): boolean {
	if (origin == null) return false
	if (origin === ownOrigin) return true
	let a: URL, b: URL
	try {
		a = new URL(origin)
		b = new URL(ownOrigin)
	} catch {
		return false
	}
	if (a.protocol !== b.protocol || a.port !== b.port) return false
	const ha = a.hostname.toLowerCase()
	const hb = b.hostname.toLowerCase()
	const isNamed = (h: string) => h.includes('.') && !/^[\d.]+$/.test(h) && !h.includes(':')
	if (!isNamed(ha) || !isNamed(hb)) return false
	if (ha.endsWith('.' + hb) || hb.endsWith('.' + ha)) return true
	const parent = (h: string) => h.slice(h.indexOf('.') + 1)
	return parent(ha) === parent(hb) && parent(ha).split('.').length >= 2
}
