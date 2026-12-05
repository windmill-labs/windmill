import { describe, expect, it } from 'vitest'
import type { PrincipalAccess } from '$lib/gen'
import type { Needs } from './detectNeeds'
import { checkGrant, hasGap } from './neededAccess'

const flow = { kind: 'flow', path: 'f/fin/close' } as const

function needs(runs_as: Needs['runs_as']): Needs {
	return {
		runs_as,
		references: [
			{ kind: 'flow', path: 'f/fin/close', access: 'read', reader: { type: 'root' }, sources: [] },
			{
				kind: 'resource',
				path: 'f/fin/db',
				access: 'read',
				reader: { type: 'root' },
				sources: ['f/fin/close › a']
			},
			{
				kind: 'variable',
				path: 'f/fin/key',
				access: 'read',
				reader: { type: 'root' },
				sources: ['f/fin/close › b']
			}
		],
		others: [],
		errors: []
	}
}

function reaches(principal: string, ...keys: string[]): PrincipalAccess {
	return {
		principal,
		is_admin: false,
		groups: [],
		folders: [],
		items: keys.map((key) => {
			const [kind, path] = key.split(':')
			return { kind, path, write: false, reasons: [] }
		})
	} as unknown as PrincipalAccess
}

describe('checkGrant', () => {
	it('lists only what the grantee cannot open, never the item just granted', () => {
		const check = checkGrant(
			needs({ type: 'caller' }),
			flow,
			'g/analysts',
			reaches('g/analysts', 'flow:f/fin/close', 'variable:f/fin/key'),
			undefined
		)
		expect(check.grantee.map((r) => r.key)).toEqual(['resource:f/fin/db'])
		expect(check.grantee[0].use).toBe('Read in step a')
		expect(check.account).toBeUndefined()
	})

	it('keeps a script that shares the granted flow’s path', () => {
		const shared = needs({ type: 'caller' })
		shared.references.push({
			kind: 'script',
			path: 'f/fin/close',
			access: 'run',
			reader: { type: 'root' },
			sources: ['f/fin/close › c']
		})
		const check = checkGrant(
			shared,
			flow,
			'g/analysts',
			reaches('g/analysts', 'flow:f/fin/close', 'resource:f/fin/db', 'variable:f/fin/key'),
			undefined
		)
		expect(check.grantee.map((r) => r.key)).toEqual(['script:f/fin/close'])
	})

	it("checks the run-as account's access, not the grantee's, when the item runs as one", () => {
		const check = checkGrant(
			needs({ type: 'account', principal: 'u/bob' }),
			flow,
			'g/analysts',
			reaches('g/analysts', 'flow:f/fin/close'),
			reaches('u/bob', 'resource:f/fin/db')
		)
		expect(check.grantee).toEqual([])
		expect(check.account?.rows.map((r) => r.key)).toEqual(['variable:f/fin/key'])
		expect(hasGap(check)).toBe(true)
	})
})
