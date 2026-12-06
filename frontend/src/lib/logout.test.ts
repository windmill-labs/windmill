import { describe, it, expect, vi, beforeEach } from 'vitest'

vi.mock('./onboardingProfile', () => ({ noteSessionEmail: vi.fn() }))
vi.mock('./components/sidebar/accountSetup.svelte', () => ({
	accountSetup: { reset: vi.fn() }
}))
vi.mock('./storeUtils', () => ({ clearStores: vi.fn() }))
vi.mock('$lib/gen', () => ({ UserService: { logout: vi.fn(async () => {}) } }))

import { clearUser } from './logout'
import { UserService } from '$lib/gen'

describe('clearUser', () => {
	beforeEach(() => {
		sessionStorage.clear()
		localStorage.clear()
		vi.clearAllMocks()
	})

	it("returns the backend's answer (LOGOUT_REDIRECT_URL), undefined when the call fails", async () => {
		vi.mocked(UserService.logout).mockResolvedValueOnce('https://idp.example/logout' as never)
		expect(await clearUser()).toBe('https://idp.example/logout')

		vi.mocked(UserService.logout).mockRejectedValueOnce(new Error('down'))
		expect(await clearUser()).toBeUndefined()
	})

	it('drops credential-bearing localStorage entries and keeps preferences', async () => {
		const credentialKeys = ['oauth-callback', 'mcp-oauth-callback', 'test_dev_token']
		for (const key of credentialKeys) {
			localStorage.setItem(key, 'a-token')
		}
		localStorage.setItem('dark-mode', 'true')

		await clearUser()

		for (const key of credentialKeys) {
			expect(localStorage.getItem(key)).toBeNull()
		}
		expect(localStorage.getItem('dark-mode')).toBe('true')
	})

	it("drops the Home snapshot app.html would paint", async () => {
		localStorage.setItem('wm-home-snapshot', '{}')

		await clearUser()

		expect(localStorage.getItem('wm-home-snapshot')).toBeNull()
	})

	// Logging out while impersonating must not leave the impersonator's own token behind.
	it('drops the impersonation token backup', async () => {
		sessionStorage.setItem('pre_impersonation_token', 'a-token')
		sessionStorage.setItem('pre_impersonation_email', 'admin@windmill.dev')

		await clearUser()

		expect(sessionStorage.getItem('pre_impersonation_token')).toBeNull()
		expect(sessionStorage.getItem('pre_impersonation_email')).toBeNull()
	})
})
