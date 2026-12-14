import { beforeEach, describe, expect, it } from 'vitest'
import { consentToSeed, seedKey, takeSeedConsent } from './seedConsent'

describe('seed consent', () => {
	beforeEach(() => localStorage.clear())

	it('lets the asked-for seed through once', () => {
		consentToSeed(seedKey('hub', 43))
		expect(takeSeedConsent(seedKey('hub', 44))).toBe(false)
		expect(takeSeedConsent(seedKey('hub', 43))).toBe(true)
		expect(takeSeedConsent(seedKey('hub', 43))).toBe(false)
	})

	it('expires and is scoped to the workspace', () => {
		consentToSeed(seedKey('template', 'u/a/app', 'ws1'))
		expect(takeSeedConsent(seedKey('template', 'u/a/app', 'ws2'))).toBe(false)
		expect(takeSeedConsent(seedKey('template', 'u/a/app', 'ws1'), Date.now() + 61_000)).toBe(false)
		expect(takeSeedConsent(seedKey('template', 'u/a/app', 'ws1'))).toBe(false)
	})
})
