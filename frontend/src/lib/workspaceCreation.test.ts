import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'

// The module reaches the API for the username policy and the workspace list; the name
// helper touches neither. `getGlobal` is a spy so the policy's failure path can be driven.
const getGlobal = vi.fn()
const getSignupStatus = vi.fn()
const globalWhoami = vi.fn()
const isCloudHosted = vi.fn(() => false)
vi.mock('./gen', () => ({
	SettingService: {
		get getGlobal() {
			return getGlobal
		}
	},
	UserService: {
		getSignupStatus: () => getSignupStatus(),
		globalWhoami: () => globalWhoami()
	},
	WorkspaceService: {}
}))
vi.mock('./stores', () => ({ usersWorkspaceStore: { set: () => {} } }))
vi.mock('./storeUtils', () => ({ switchWorkspace: () => {} }))
vi.mock('./cloud', () => ({ isCloudHosted: () => isCloudHosted() }))

import {
	defaultWorkspaceName,
	loadUsernamePolicy,
	usernameFromName,
	workspaceCreationAccess
} from './workspaceCreation'

describe('defaultWorkspaceName', () => {
	it('names the workspace after the person, not the address', () => {
		expect(defaultWorkspaceName(undefined, 'bob@example.com')).toBe("Bob's workspace")
		expect(defaultWorkspaceName(undefined, 'ada.lovelace@example.com')).toBe(
			"Ada Lovelace's workspace"
		)
		expect(defaultWorkspaceName(undefined, 'jean-luc_picard+wm@example.com')).toBe(
			"Jean Luc Picard Wm's workspace"
		)
	})

	it('prefers the name the login provider gave', () => {
		expect(defaultWorkspaceName('Ruben', 'r.k@example.com')).toBe("Ruben's workspace")
		// Blank is not a name: fall back rather than produce "'s workspace".
		expect(defaultWorkspaceName('   ', 'bob@example.com')).toBe("Bob's workspace")
	})

	it('falls back rather than offering a name the backend refuses', () => {
		// Over the 50-char cap the field would be prefilled with something rejected on submit.
		expect(defaultWorkspaceName('Bartholomew Maximilian Featherstonehaugh III', undefined)).toBe(
			'My workspace'
		)
		// Nothing to derive from at all.
		expect(defaultWorkspaceName(undefined, undefined)).toBe('My workspace')
		expect(defaultWorkspaceName(undefined, '@example.com')).toBe('My workspace')
	})
})

describe('usernameFromName', () => {
	// The quick form submits this without showing it, so a suggestion the server refuses fails
	// with nothing on screen that explains why.
	it('keeps only what the username rule accepts', () => {
		expect(usernameFromName("O'Connor")).toBe('oconnor')
		expect(usernameFromName('alice+demo')).toBe('alicedemo')
		expect(usernameFromName('Jean-Luc')).toBe('jeanluc')
		expect(usernameFromName('ada.lovelace')).toBe('adalovelace')
	})

	it('answers undefined when nothing usable is left', () => {
		// The caller opens the full form instead of prefilling something unusable.
		expect(usernameFromName('++')).toBeUndefined()
		expect(usernameFromName('')).toBeUndefined()
	})

	it('answers undefined rather than a value the column cannot hold', () => {
		// `usr.username` is VARCHAR(50) while the name and email it is derived from run to 255,
		// and `create_workspace` inserts it untruncated.
		expect(usernameFromName('a'.repeat(50))).toBe('a'.repeat(50))
		expect(usernameFromName('a'.repeat(51))).toBeUndefined()
	})
})

describe('loadUsernamePolicy', () => {
	// Neither default is safe — `create_workspace` refuses a username on an automating
	// instance and requires one otherwise — so an unreadable setting has to reach the caller
	// as a failure rather than as a guess it cannot tell apart from an answer.
	it('rejects rather than guessing when the setting cannot be read', async () => {
		getGlobal.mockRejectedValueOnce(new Error('502'))
		await expect(loadUsernamePolicy()).rejects.toThrow('502')
	})

	it('automates when the setting says so, and when it is unset', async () => {
		getGlobal.mockResolvedValueOnce(true)
		expect(await loadUsernamePolicy()).toEqual({ automate: true })
		getGlobal.mockResolvedValueOnce(null)
		expect(await loadUsernamePolicy()).toEqual({ automate: true })
	})
})

describe('workspaceCreationAccess on the cloud', () => {
	beforeEach(() => {
		isCloudHosted.mockReturnValue(true)
		getSignupStatus.mockResolvedValue({ disabled: true, message: 'Back on Monday' })
		globalWhoami.mockResolvedValue({ super_admin: false })
	})
	afterEach(() => isCloudHosted.mockReturnValue(false))

	it('refuses with the reason while new workspaces are disabled', async () => {
		expect(await workspaceCreationAccess(false)).toEqual({
			allowed: false,
			reason: 'Back on Monday'
		})
	})

	it('lets a superadmin through even when the caller does not know it yet', async () => {
		globalWhoami.mockResolvedValue({ super_admin: true })
		expect(await workspaceCreationAccess(false)).toEqual({ allowed: true })
	})

	it('allows creation when enabled, or when the status cannot be read', async () => {
		getSignupStatus.mockResolvedValueOnce({ disabled: false })
		expect(await workspaceCreationAccess(false)).toEqual({ allowed: true })
		getSignupStatus.mockRejectedValueOnce(new Error('502'))
		expect(await workspaceCreationAccess(false)).toEqual({ allowed: true })
	})
})
