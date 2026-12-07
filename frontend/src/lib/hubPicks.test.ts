import { describe, expect, it } from 'vitest'
import { hubPicks } from './hubPicks'
import { FULL_CAPABILITIES } from './workspaceRoles'
import type { RoleCapabilities } from './gen'

const composer: RoleCapabilities = { ...FULL_CAPABILITIES, code: false, flows: 'compose' }

describe('hubPicks', () => {
	it('gives a role with code every script, whatever it sets', () => {
		const p = hubPicks(FULL_CAPABILITIES, {})
		expect(p.hub).toBe(true)
		expect(p.allowed).toBe(undefined)
		expect(p.allows('gmail', false)).toBe(true)
	})

	it('gives "all" every script', () => {
		const p = hubPicks(composer, 'all')
		expect(p.hub).toBe(true)
		expect(p.allowed).toBe(undefined)
		expect(p.allows('gmail', false)).toBe(true)
	})

	it('keeps only read-only scripts of an integration at Read, matching names in any case', () => {
		const p = hubPicks(composer, { Slack: 'read', github: 'write' })
		expect(p.hub).toBe(true)
		expect(JSON.parse(p.allowed!)).toEqual({ slack: 'read', github: 'write' })
		expect(p.allows('Slack', true)).toBe(true)
		expect(p.allows('slack', false)).toBe(false)
		expect(p.allows('slack', undefined)).toBe(false)
		expect(p.allows('GitHub', false)).toBe(true)
		expect(p.allows('gmail', true)).toBe(false)
	})

	it('gives nothing to a role that picks no scripts, or sets nothing', () => {
		const runner: RoleCapabilities = {
			...composer,
			flows: 'none',
			apps: 'none',
			manage_schedules: false,
			manage_triggers: false
		}
		expect(hubPicks(runner, 'all').hub).toBe(false)
		expect(hubPicks(runner, 'all').allows('slack', true)).toBe(false)
		expect(hubPicks(composer, undefined).hub).toBe(false)
		expect(hubPicks(composer, {}).hub).toBe(false)
	})
})
