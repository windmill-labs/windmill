import { describe, expect, it } from 'vitest'
import { clientIpHeaderError, trustedProxiesErrors } from './clientIpTrust'

// The same inputs as `stored_trusted_proxies_refuse_what_is_not_a_proxy` in `client_ip.rs`:
// the form must refuse exactly what the server refuses.
describe('trustedProxiesErrors', () => {
	it('accepts proxies', () => {
		for (const ok of ['private, 10.1.2.3, 172.20.0.0/16, caddy, fd00::/8', 'none', '', '::ffff:10.0.0.1']) {
			expect(trustedProxiesErrors(ok), ok).toEqual([])
		}
	})
	it('refuses what is not a proxy', () => {
		for (const bad of [
			'0.0.0.0/0',
			'::/0',
			'10.0.0.0/8, 104.16.0.0/12',
			'162.158.1.1',
			'2606:4700::/48',
			'10.0.0.0/33',
			'10.0.0.256',
			'none, 10.0.0.1',
			'not a host!'
		]) {
			expect(trustedProxiesErrors(bad).length, bad).toBeGreaterThan(0)
		}
	})
	it('refuses X-Forwarded-For as the client IP header', () => {
		expect(clientIpHeaderError('X-Forwarded-For')).toBeDefined()
		expect(clientIpHeaderError('CF-Connecting-IP')).toBeUndefined()
	})
})
