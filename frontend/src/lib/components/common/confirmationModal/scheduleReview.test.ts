import { expect, it } from 'vitest'
import { scheduledInputs, scheduledRunAs, scheduleTiming } from './scheduleReview'

it('shows only declared, unmasked scalar values in the schedule review', () => {
	const args = {
		amount: 1650,
		extra: 999,
		private: 12345,
		nested: { value: 'secret' },
		url: 'https://example.test/secret',
		reference: '$var:f/team/key',
		notify: false
	}
	const properties = {
		amount: { type: 'number', title: 'Expense amount' },
		private: { type: 'number', password: true },
		nested: { type: 'object' },
		url: { type: 'string' },
		reference: { type: 'string', password: true },
		notify: { type: 'boolean' }
	}
	expect(scheduledInputs(args, { properties })).toBe(
		'Scheduled inputs · Expense amount = 1650 · notify = false · 5 values hidden'
	)
	expect(scheduledInputs(args)).toBe('Scheduled inputs · 7 values hidden')
})

it('uses the flow override ahead of the permitted schedule account', () => {
	const user = { username: 'owner', is_admin: true }
	const trigger = {
		type: 'schedule' as const,
		draftConfig: { permissioned_as: 'u/scheduler', preserve_permissioned_as: true }
	}
	expect(scheduledRunAs(trigger, user)).toContain('Runs as scheduler')
	expect(scheduledRunAs(trigger, user, undefined, 'u/service')).toContain('Runs as service')
	expect(scheduledRunAs(trigger, { ...user, is_admin: false })).toContain('Runs as you (owner)')
})

it('keeps legacy weekday numbers intact and ignores expired pauses', () => {
	const draftConfig = {
		schedule: '0 0 9 * * 2-6',
		cron_version: 'v1',
		timezone: 'Europe/Paris',
		paused_until: '2000-01-01T10:00:00Z'
	}
	expect(scheduleTiming({ type: 'schedule', draftConfig })).toEqual({
		cadence: '0 0 9 * * 2-6 · Europe/Paris',
		pausedUntil: undefined
	})
})
