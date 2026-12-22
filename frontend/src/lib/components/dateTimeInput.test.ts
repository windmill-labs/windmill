import { afterEach, beforeEach, expect, it } from 'vitest'
import { fromDateAndTime, isZoneless, parseDateTime, toDateAndTime } from './dateTimeInput'

const tz = process.env.TZ
beforeEach(() => {
	process.env.TZ = 'Europe/Paris'
})
afterEach(() => {
	if (tz === undefined) delete process.env.TZ
	else process.env.TZ = tz
})

it('reads a zone-less naive value as its digits, outside UTC too', () => {
	expect(parseDateTime('2027-09-09T10:00', 'naive').getUTCHours()).toBe(10)
	expect(parseDateTime('2027-09-09T10:00', 'local').getUTCHours()).toBe(8)
})

it.each([
	// zone-less: its own digits, 02:30 on the day Paris skips that hour included
	['2026-12-22T10:00:00', '2026-12-22', '10:00'],
	['2026-12-22 10:00:12.345678', '2026-12-22', '10:00'],
	['2026-03-29T02:30:00', '2026-03-29', '02:30'],
	['2026-12-22', '2026-12-22', '00:00'],
	// zoned: the user's local time
	['2026-12-22T10:00:00Z', '2026-12-22', '11:00'],
	['2026-12-22T23:30:00.000Z', '2026-12-23', '00:30'],
	['2026-12-22T10:00:00+05:30', '2026-12-22', '05:30'],
	['2026-12-22T10:00:00-0800', '2026-12-22', '19:00']
])('shows %s as %s %s in local mode', (value, date, time) => {
	expect(toDateAndTime(value, 'local')).toEqual({ date, time })
})

it('shows nothing for a value that is not a date', () => {
	expect(toDateAndTime('tomorrow', 'local')).toBeUndefined()
})

it.each([
	['2026-12-22T10:00:00', 'local', '2026-12-24T09:15:00'],
	['2026-12-22T10:00:00', 'naive', '2026-12-24T09:15:00'],
	['2026-12-22T10:00:00Z', 'local', '2026-12-24T08:15:00.000Z'],
	['2026-12-22T10:00:00+05:30', 'local', '2026-12-24T08:15:00.000Z'],
	['2026-12-22T10:00:00Z', 'naive', '2026-12-24T09:15:00.000Z']
] as const)('editing %s in %s mode writes %s', (value, timezone, expected) => {
	expect(fromDateAndTime('2026-12-24', '09:15', timezone, isZoneless(value))).toBe(expected)
})
