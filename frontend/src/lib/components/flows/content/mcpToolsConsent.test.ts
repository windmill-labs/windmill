import { beforeEach, describe, expect, it, vi } from 'vitest'

describe('mcpToolsConsent', () => {
	beforeEach(() => {
		localStorage.clear()
		vi.resetModules()
	})

	it('lists automatically only for a resource listed at the user request, per workspace', async () => {
		const { hasListedMcpTools, rememberListedMcpTools } = await import('./mcpToolsConsent')
		expect(hasListedMcpTools('ws', 'u/other/mcp')).toBe(false)
		rememberListedMcpTools('ws', 'f/team/mcp')
		expect(hasListedMcpTools('ws', 'f/team/mcp')).toBe(true)
		expect(hasListedMcpTools('other_ws', 'f/team/mcp')).toBe(false)

		// Survives a reload, so reopening a saved step lists its tools again.
		vi.resetModules()
		const reloaded = await import('./mcpToolsConsent')
		expect(reloaded.hasListedMcpTools('ws', 'f/team/mcp')).toBe(true)
	})
})
