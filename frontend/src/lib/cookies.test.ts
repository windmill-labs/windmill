import { describe, expect, it } from 'vitest'
import { connectResultOrigin } from './cookies'

describe('connectResultOrigin', () => {
	it('accepts this host on another port or scheme, and hosts of this domain at any depth', () => {
		expect(connectResultOrigin('http://localhost:8000', 'http://localhost:3000')).toBe(true)
		expect(connectResultOrigin('https://wm.example.com', 'http://wm.example.com:8080')).toBe(true)
		expect(connectResultOrigin('https://wm.example.com', 'https://apps.example.com')).toBe(true)
		expect(connectResultOrigin('https://wm.example.com', 'https://apps.eu.example.com')).toBe(true)
	})

	it('refuses other hosts, other addresses and non-web origins', () => {
		expect(connectResultOrigin('http://127.0.0.1:8000', 'http://localhost:3000')).toBe(false)
		expect(connectResultOrigin('http://10.0.0.1', 'http://127.0.0.1')).toBe(false)
		expect(connectResultOrigin('https://wm.other.com', 'https://wm.example.com')).toBe(false)
		expect(connectResultOrigin('null', 'http://localhost:3000')).toBe(false)
		expect(connectResultOrigin(null, 'http://localhost:3000')).toBe(false)
	})
})
