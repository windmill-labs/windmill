import { describe, it, expect, vi } from 'vitest'

vi.mock('$lib/gen', () => ({ SettingService: {}, WorkspaceService: {} }))

import { parseScopeParam } from './mcpAuth'

describe('parseScopeParam', () => {
	it('splits on spaces as the server does', () => {
		expect(parseScopeParam(' mcp:scripts:f/x/*  mcp:runnables_as_tools ')).toEqual([
			'mcp:scripts:f/x/*',
			'mcp:runnables_as_tools'
		])
	})

	it('refuses separators the server does not split on', () => {
		for (const sep of ['\u0085', '\t', '\n', ' ', ' ']) {
			expect(parseScopeParam(`mcp:scripts:f/x/*${sep}mcp:all`)).toBeUndefined()
		}
	})
})
