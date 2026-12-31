import { describe, expect, it } from 'vitest'
import { mcpConnectionFingerprint } from './enabledServers'

describe('mcpConnectionFingerprint', () => {
	const server = {
		url: 'https://mcp.example/sse',
		token: '$var:u/me/mcp_token',
		headers: { 'X-Team': 'a' },
		name: 'Example',
		description: 'first'
	}

	// Each change here would switch the server off for everyone who turned it on.
	it('changes only with where the credentials go or which ones are sent', async () => {
		const base = await mcpConnectionFingerprint(server)
		expect(await mcpConnectionFingerprint({ ...server, name: 'Renamed', description: 'x' })).toBe(
			base
		)
		expect(
			await mcpConnectionFingerprint({ ...server, headers: { 'X-Team': 'a' }, extra: 1 })
		).toBe(base)
		for (const changed of [
			{ url: 'https://other.example/sse' },
			{ token: '$var:u/someone/token' },
			{ headers: { 'X-Team': 'b' } }
		]) {
			expect(await mcpConnectionFingerprint({ ...server, ...changed })).not.toBe(base)
		}
	})
})
