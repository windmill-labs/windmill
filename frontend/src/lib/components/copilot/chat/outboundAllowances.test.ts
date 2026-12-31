// @vitest-environment jsdom
import { beforeEach, describe, expect, it } from 'vitest'
import { userStore } from '$lib/stores'
import { checkMcpConsent, setMcpEnabled } from '$lib/components/mcp/enabledServers'
import {
	allowTargetInWorkspace,
	targetAllowedInWorkspace,
	workspaceAllowedTargets
} from './outboundAllowances'

describe('outbound allowances', () => {
	beforeEach(() => {
		localStorage.clear()
		userStore.set({ email: 'me@example.com' } as any)
	})

	it('keeps a host per workspace and account', () => {
		expect(allowTargetInWorkspace('ws', 'web:docs.example')).toBe(true)
		expect(targetAllowedInWorkspace('ws', 'web:docs.example')).toBe(true)
		expect(targetAllowedInWorkspace('other', 'web:docs.example')).toBe(false)
		userStore.set({ email: 'someone@example.com' } as any)
		expect(targetAllowedInWorkspace('ws', 'web:docs.example')).toBe(false)
	})

	// The allowance is for the connection the user turned the server on with, not its path.
	it('lets an MCP server allowance lapse with the connection it was given for', () => {
		expect(allowTargetInWorkspace('ws', 'mcp:u/me/srv')).toBe(false)
		setMcpEnabled('ws', 'u/me/srv', true)
		checkMcpConsent('ws', 'u/me/srv', 'conn-1')
		expect(allowTargetInWorkspace('ws', 'mcp:u/me/srv')).toBe(true)
		expect(workspaceAllowedTargets('ws')).toEqual(['mcp:u/me/srv'])

		expect(checkMcpConsent('ws', 'u/me/srv', 'conn-2')).toBe(false)
		expect(targetAllowedInWorkspace('ws', 'mcp:u/me/srv')).toBe(false)
		expect(workspaceAllowedTargets('ws')).toEqual([])
	})
})
