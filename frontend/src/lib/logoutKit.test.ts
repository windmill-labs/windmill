import { describe, it, expect, vi, beforeEach } from 'vitest'

const { clearUser, goto, sendUserToast } = vi.hoisted(() => ({
	clearUser: vi.fn(),
	goto: vi.fn(),
	sendUserToast: vi.fn()
}))
vi.mock('./logout', () => ({ clearUser }))
vi.mock('$lib/navigation', () => ({ goto }))
vi.mock('./toast', () => ({ sendUserToast }))

import { logout } from './logoutKit'

describe('logout', () => {
	beforeEach(() => {
		vi.clearAllMocks()
		vi.stubGlobal('window', { location: { href: 'https://windmill.example/' } })
	})

	it('goes to LOGOUT_REDIRECT_URL when the backend answers with one', async () => {
		clearUser.mockResolvedValueOnce('https://idp.example/logout')
		await logout()
		expect(window.location.href).toBe('https://idp.example/logout')
		expect(goto).not.toHaveBeenCalled()
	})

	it('goes to the login page otherwise', async () => {
		clearUser.mockResolvedValueOnce('logged out successfully')
		await logout()
		expect(window.location.href).toBe('https://windmill.example/')
		expect(goto).toHaveBeenCalledWith('/user/login')
		expect(sendUserToast).toHaveBeenCalled()
	})
})
