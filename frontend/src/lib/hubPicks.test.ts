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
		const p = hubPicks(composer, { slack: 'read', github: 'write' })
		expect(p.hub).toBe(true)
		expect(JSON.parse(p.allowed!)).toEqual({ slack: 'read', github: 'write' })
		expect(p.allows('Slack', true)).toBe(true)
		expect(p.allows('slack', false)).toBe(false)
		expect(p.allows('slack', undefined)).toBe(false)
		expect(p.allows('GitHub', false)).toBe(true)
		expect(p.allows('gmail', true)).toBe(false)
	})

	it('gives the `*` level to every integration the list does not name', () => {
		const p = hubPicks(composer, { '*': 'read', stripe: 'none', github: 'write' })
		expect(p.hub).toBe(true)
		expect(JSON.parse(p.allowed!)).toEqual({ '*': 'read', stripe: 'none', github: 'write' })
		expect(p.hubAllowed).toBe(undefined)
		expect(p.allows('gmail', true)).toBe(true)
		expect(p.allows('gmail', false)).toBe(false)
		expect(p.allows('Stripe', true)).toBe(false)
		expect(p.allows('github', false)).toBe(true)
	})

	it('reads a named integration at the default level as that level', () => {
		const r = hubPicks(composer, { '*': 'read', slack: 'read' })
		expect(r.allows('slack', false)).toBe(false)
		expect(r.allows('slack', true)).toBe(true)
		expect(r.allows('gmail', true)).toBe(true)
		const w = hubPicks(composer, { '*': 'write', github: 'write' })
		expect(w.hub).toBe(true)
		expect(w.allows('github', false)).toBe(true)
		expect(w.allows('gmail', false)).toBe(true)
	})

	it('excludes an integration at none under a write default', () => {
		const p = hubPicks(composer, { '*': 'write', stripe: 'none' })
		expect(p.allows('gmail', false)).toBe(true)
		expect(p.allows('stripe', true)).toBe(false)
	})

	it('sends the Hub only the named grants when there is no default', () => {
		const p = hubPicks(composer, { '*': 'none', slack: 'read', stripe: 'none' })
		expect(JSON.parse(p.hubAllowed!)).toEqual({ slack: 'read' })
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
		expect(hubPicks(composer, { '*': 'none', slack: 'none' }).hub).toBe(false)
	})
})
