import { describe, expect, it } from 'vitest'
import { sameTopDomainOrigin } from './cookies'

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
