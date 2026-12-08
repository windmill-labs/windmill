import { describe, expect, it } from 'vitest'
import { connectResultOrigin, sameTopDomainOrigin } from './cookies'

describe('sameTopDomainOrigin', () => {
	it('matches the same origin and hosts of the same domain', () => {
		expect(sameTopDomainOrigin('https://wm.example.com', 'https://wm.example.com')).toBe(true)
		expect(sameTopDomainOrigin('https://wm.example.com', 'https://apps.example.com')).toBe(true)
		expect(sameTopDomainOrigin('https://example.com', 'https://apps.example.com')).toBe(true)
		expect(sameTopDomainOrigin('http://localhost:3000', 'http://localhost:3000')).toBe(true)
	})

	it('does not match another domain, scheme, port or address', () => {
		expect(sameTopDomainOrigin('https://other.com', 'https://wm.example.com')).toBe(false)
		expect(sameTopDomainOrigin('https://example.com', 'https://other.com')).toBe(false)
		expect(sameTopDomainOrigin('https://wm.other.com', 'https://wm.example.com')).toBe(false)
		expect(sameTopDomainOrigin('http://wm.example.com', 'https://apps.example.com')).toBe(false)
		expect(sameTopDomainOrigin('https://a.example.com:8443', 'https://b.example.com')).toBe(false)
		expect(sameTopDomainOrigin('http://10.0.0.2', 'http://10.0.0.1')).toBe(false)
		expect(sameTopDomainOrigin('http://localhost:3001', 'http://localhost:3000')).toBe(false)
		expect(sameTopDomainOrigin('null', 'https://wm.example.com')).toBe(false)
		expect(sameTopDomainOrigin(null, 'https://wm.example.com')).toBe(false)
	})
})

describe('connectResultOrigin', () => {
	it('also accepts the base URL on another port of this host', () => {
		expect(connectResultOrigin('http://localhost:8000', 'http://localhost:3000')).toBe(true)
		expect(connectResultOrigin('https://wm.example.com', 'http://wm.example.com:8080')).toBe(true)
		expect(connectResultOrigin('https://wm.example.com', 'https://apps.example.com')).toBe(true)
		expect(connectResultOrigin('http://wm.example.com:8000', 'https://apps.example.com')).toBe(true)
	})

	it('refuses other hosts and non-web origins', () => {
		expect(connectResultOrigin('http://127.0.0.1:8000', 'http://localhost:3000')).toBe(false)
		expect(connectResultOrigin('https://wm.other.com', 'https://wm.example.com')).toBe(false)
		expect(connectResultOrigin('null', 'http://localhost:3000')).toBe(false)
		expect(connectResultOrigin(null, 'http://localhost:3000')).toBe(false)
	})
})
