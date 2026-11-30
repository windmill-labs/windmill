// Mirrors the checks `windmill_common::client_ip::validate_setting` applies on save, so the
// Client IP settings refuse the same values before the server does.

/** https://www.cloudflare.com/ips-v4 and /ips-v6, as embedded in `client_ip.rs`. */
const CLOUDFLARE = [
	'173.245.48.0/20',
	'103.21.244.0/22',
	'103.22.200.0/22',
	'103.31.4.0/22',
	'141.101.64.0/18',
	'108.162.192.0/18',
	'190.93.240.0/20',
	'188.114.96.0/20',
	'197.234.240.0/22',
	'198.41.128.0/17',
	'162.158.0.0/15',
	'104.16.0.0/13',
	'104.24.0.0/14',
	'172.64.0.0/13',
	'131.0.72.0/22',
	'2400:cb00::/32',
	'2606:4700::/32',
	'2803:f800::/32',
	'2405:b500::/32',
	'2405:8100::/32',
	'2a06:98c0::/29',
	'2c0f:f248::/32'
]

type Net = { v6: boolean; addr: bigint; prefix: number }

function parseV4(s: string): bigint | undefined {
	const parts = s.split('.')
	if (parts.length !== 4) return undefined
	let n = 0n
	for (const p of parts) {
		if (!/^\d{1,3}$/.test(p) || Number(p) > 255) return undefined
		n = (n << 8n) | BigInt(p)
	}
	return n
}

function parseV6(s: string): bigint | undefined {
	if (!/^[0-9a-fA-F:.]+$/.test(s) || s.split('::').length > 2) return undefined
	const [head, tail] = s.includes('::') ? s.split('::') : [s, undefined]
	const groups = (g: string) => (g === '' ? [] : g.split(':'))
	const h = groups(head)
	const t = tail === undefined ? [] : groups(tail)
	const words: number[] = []
	const push = (list: string[], isLast: boolean) => {
		for (let i = 0; i < list.length; i++) {
			const g = list[i]
			if (isLast && i === list.length - 1 && g.includes('.')) {
				const v4 = parseV4(g)
				if (v4 === undefined) return false
				words.push(Number(v4 >> 16n), Number(v4 & 0xffffn))
			} else if (/^[0-9a-fA-F]{1,4}$/.test(g)) {
				words.push(parseInt(g, 16))
			} else {
				return false
			}
		}
		return true
	}
	if (!push(h, tail === undefined)) return undefined
	const headLen = words.length
	if (!push(t, true)) return undefined
	if (tail === undefined ? words.length !== 8 : words.length > 7) return undefined
	const full = [
		...words.slice(0, headLen),
		...Array(8 - words.length).fill(0),
		...words.slice(headLen)
	]
	return full.reduce((n, w) => (n << 16n) | BigInt(w), 0n)
}

function parseNet(s: string): Net | undefined {
	const [addr, prefix, ...rest] = s.split('/')
	if (rest.length) return undefined
	const v4 = parseV4(addr)
	const v6 = v4 === undefined ? parseV6(addr) : undefined
	if (v4 === undefined && v6 === undefined) return undefined
	const isV6 = v4 === undefined
	const max = isV6 ? 128 : 32
	if (prefix !== undefined && !/^\d{1,3}$/.test(prefix)) return undefined
	const p = prefix === undefined ? max : Number(prefix)
	if (p > max) return undefined
	return { v6: isV6, addr: (v4 ?? v6)!, prefix: p }
}

function network(n: Net): bigint {
	const bits = BigInt(n.v6 ? 128 : 32)
	const host = bits - BigInt(n.prefix)
	return (n.addr >> host) << host
}

/** Whether `n` contains `other`'s network address: either containing the other is an overlap. */
function containsAddr(n: Net, other: Net): boolean {
	if (n.v6 !== other.v6) return false
	const host = BigInt((n.v6 ? 128 : 32) - n.prefix)
	return network(n) >> host === network(other) >> host
}

const CLOUDFLARE_NETS = CLOUDFLARE.map((c) => [c, parseNet(c)!] as const)

function isHostname(s: string): boolean {
	return (
		s.length <= 253 &&
		s
			.split('.')
			.every(
				(l) => l.length > 0 && l.length <= 63 && !l.startsWith('-') && /^[A-Za-z0-9_-]+$/.test(l)
			) &&
		!/^\d+$/.test(s.split('.').pop() ?? '')
	)
}

/** Why each entry of a `trusted_proxies` value is refused, empty when it can be saved. */
export function trustedProxiesErrors(value: unknown): string[] {
	if (value === undefined || value === null) return []
	if (typeof value !== 'string') return ['must be text: a comma-separated list']
	if (!value || value.trim().toLowerCase() === 'none') return []
	const errors: string[] = []
	for (const s of value
		.split(',')
		.map((s) => s.trim())
		.filter(Boolean)) {
		if (s.toLowerCase() === 'private') continue
		const net = parseNet(s)
		if (net) {
			if (net.prefix === 0) {
				errors.push(`${s} trusts every address, so any client could name its own`)
				continue
			}
			const cf = CLOUDFLARE_NETS.find(([, c]) => containsAddr(c, net) || containsAddr(net, c))
			if (cf) {
				errors.push(`${s} overlaps Cloudflare's range ${cf[0]}: turn on Trust Cloudflare instead`)
			}
		} else if (s.toLowerCase() === 'none') {
			errors.push('none trusts no proxy only on its own, not among other entries')
		} else if (!isHostname(s)) {
			errors.push(`${s} is not an IP address, a CIDR, a hostname or private`)
		}
	}
	return errors
}

/** Why a `client_ip_header` value is refused, if it is. */
export function clientIpHeaderError(value: unknown): string | undefined {
	if (value === undefined || value === null) return undefined
	if (typeof value !== 'string') return 'must be text: a header name'
	const v = value.trim()
	if (!v) return undefined
	if (!/^[!#$%&'*+\-.^_`|~0-9A-Za-z]+$/.test(v)) return `${v} is not a header name`
	if (v.toLowerCase() === 'x-forwarded-for') {
		return 'X-Forwarded-For is read by default, from the right: leave this empty'
	}
	return undefined
}

const PRIVATE_NETS = ['10.0.0.0/8', '172.16.0.0/12', '192.168.0.0/16', 'fc00::/7'].map(
	(n) => parseNet(n)!
)

/** Whether a trusted proxies entry trusts a whole private range, as the server's
 * `private_ranges_trusted` counts it. */
function coversPrivateRange(entry: string): boolean {
	if (entry.toLowerCase() === 'private') return true
	const net = parseNet(entry)
	return net !== undefined && PRIVATE_NETS.some((p) => net.prefix <= p.prefix && containsAddr(net, p))
}

/** `list` with `entry` appended, unless it already names it. An empty list stands for the
 * default, `private`. `keepDefault` keeps that trust; otherwise the result is narrowed to the
 * listed proxies, dropping every entry that trusts a whole private range. */
export function appendTrustedProxy(
	list: string | undefined,
	entry: string,
	keepDefault: boolean
): string {
	const base = list?.trim() ? list : keepDefault ? 'private' : ''
	const entries = base
		.split(',')
		.map((s) => s.trim())
		.filter((s) => s && s.toLowerCase() !== 'none')
		.filter((s) => keepDefault || !coversPrivateRange(s))
	if (!entries.includes(entry)) entries.push(entry)
	return entries.join(', ')
}
