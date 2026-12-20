import { expect, it } from 'vitest'
import { flowRunAs } from './flowRunAs'

const user = { username: 'editor', email: 'editor@example.test' }
const fixed = { on_behalf_of: 'u/service', on_behalf_of_email: 'service@example.test' }

it('distinguishes an unreadable deployment from one without a fixed account', () => {
	expect(flowRunAs(user, {}, undefined).live).toBeUndefined()
	expect(flowRunAs(user, {}, {})).toEqual({ test: 'You', live: 'Caller or trigger' })
})

it('shows who can keep a deployed account for tests and on deploy', () => {
	expect(flowRunAs(user, fixed, fixed)).toEqual({
		test: 'You',
		live: 'u/service',
		change: 'u/editor'
	})
	expect(flowRunAs({ ...user, is_admin: true }, fixed, fixed)).toEqual({
		test: 'u/service',
		live: 'u/service'
	})
})

it('keeps the deployed account visible while the draft removes it', () => {
	expect(flowRunAs(user, {}, fixed)).toEqual({
		test: 'You',
		live: 'u/service',
		change: 'Caller or trigger'
	})
})
