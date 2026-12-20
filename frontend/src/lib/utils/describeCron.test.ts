import { describe, expect, it } from 'vitest'
import { cronV1toV2 } from '$lib/utils'
import { describeCron, describeSchedule, parseWeeklySchedule } from './describeCron'

it('preserves lists, ranges and intervals when changing weekday numbering', () => {
	expect(cronV1toV2('0 0 9 * * 2-6')).toBe('0 0 9 * * 1-5')
	expect(cronV1toV2('0 0 9 * * 1,3-7/2')).toBe('0 0 9 * * 0,2-6/2')
	expect(cronV1toV2('0 0 9 * 6')).toBe('0 0 9 * 6 *')
})

describe('parseWeeklySchedule', () => {
	it.each([
		['0 0 12 * *', '12:00', [0, 1, 2, 3, 4, 5, 6]],
		['0 0 9 * * mon,tue,wed,thu,fri', '09:00', [1, 2, 3, 4, 5]],
		['0 5 0 * * 1-5', '00:05', [1, 2, 3, 4, 5]],
		['0 0 9 * * 1-7', '09:00', [0, 1, 2, 3, 4, 5, 6]],
		['0 5 9 * * SAT-SUN', '09:05', [0, 6]],
		['0 59 23 * * FRI,SUN', '23:59', [0, 5]]
	])('reads %s in local wall time', (cron, time, days) => {
		expect(parseWeeklySchedule(cron)).toEqual({ time, days })
	})

	it.each([
		'0 */15 * * * *',
		'30 0 9 * * *',
		'0 0 9 1 * *',
		'0 0 9 * JAN *',
		'0 0 9 * * MON#1',
		'0 0 9 * * 1-3-5',
		'0 0 9 * * * 2028',
		'0 0 24 * * *'
	])('keeps %s in the cron editor', (cron) => {
		expect(parseWeeklySchedule(cron)).toBeUndefined()
	})
})

describe('describeCron', () => {
	it.each([
		['*/30 * * * * *', 'Every 30 seconds'],
		['0 * * * * *', 'Every minute'],
		['0 */15 * * * *', 'Every 15 minutes'],
		['0 0 * * * *', 'Every hour'],
		['0 30 * * * *', 'Every hour at :30'],
		['0 0 */6 * * *', 'Every 6 hours'],
		['0 0 4 * * *', 'Every day at 4:00'],
		// five fields are padded at the end, like the schedule editor saves them
		['0 0 12 * *', 'Every day at 12:00'],
		['0 30 9 * * 1-5', 'Every weekday at 9:30'],
		['0 0 9 * * MON', 'Every Monday at 9:00'],
		['0 0 18 * * 1,3,5', 'Every Monday, Wednesday and Friday at 18:00'],
		['0 0 8 1 * *', 'Every month on the 1st at 8:00'],
		['0 0 8 22 * *', 'Every month on the 22nd at 8:00']
	])('%s → %s', (cron, text) => {
		expect(describeCron(cron)).toBe(text)
	})

	it.each(['', '   ', '0 0 8 1 1 *', '15 0 4 * * *', '0 0 4-6 * * *', 'not a cron'])(
		'leaves %s to be shown as is',
		(cron) => {
			expect(describeCron(cron)).toBeUndefined()
		}
	)
})

describe('describeSchedule', () => {
	it('names the zone of a wall-clock time only', () => {
		expect(describeSchedule('0 0 12 * * *', 'UTC')).toBe('Every day at 12:00 UTC')
		expect(describeSchedule('0 0 * * * *', 'UTC')).toBe('Every hour')
	})
})
