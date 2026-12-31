import { describe, expect, it } from 'vitest'
import { canUpgradeMcpScopes } from './mcpUpgrade'

describe('canUpgradeMcpScopes', () => {
	it('takes an unmarked mcp:all token alone', () => {
		expect(canUpgradeMcpScopes(['mcp:all'])).toBe(true)
		expect(canUpgradeMcpScopes(['mcp:all', 'mcp:workspaces:a,b'])).toBe(true)
		expect(canUpgradeMcpScopes(['mcp:favorites'])).toBe(false)
		expect(canUpgradeMcpScopes(['mcp:all:f/x/*'])).toBe(false)
		expect(canUpgradeMcpScopes([])).toBe(false)
	})

	it('leaves out a token that already gets the session toolset', () => {
		expect(canUpgradeMcpScopes(['mcp:all', 'mcp:session'])).toBe(false)
		expect(canUpgradeMcpScopes(['mcp:all', 'mcp:read_only'])).toBe(false)
		expect(canUpgradeMcpScopes(['mcp:all', 'mcp:read_run'])).toBe(false)
	})

	it('leaves out a token the upgrade would take something from', () => {
		expect(canUpgradeMcpScopes(['mcp:all', 'mcp:hub:slack'])).toBe(false)
		expect(canUpgradeMcpScopes(['mcp:all', 'variables:read:u/a/*'])).toBe(false)
		expect(canUpgradeMcpScopes(['mcp:all', 'if_jobs:filter_tags:gpu'])).toBe(true)
	})
})
