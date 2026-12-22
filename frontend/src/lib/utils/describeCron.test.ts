import { describe, expect, it } from 'vitest'
import { describeCron, describeSchedule } from './describeCron'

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
		expect(describeCron(cron, 'v2')).toBe(text)
	})

	it.each(['0 0 8 1 1 *', '15 0 4 * * *', '0 0 4-6 * * *', 'not a cron'])(
		'leaves %s to be shown as is',
		(cron) => {
			expect(describeCron(cron, 'v2')).toBeUndefined()
		}
	)

	it.each([
		['1-5', 'Every Sunday, Monday, Tuesday, Wednesday and Thursday', 'Every weekday'],
		['7', 'Every Saturday', 'Every Sunday'],
		['6-7', 'Every Friday and Saturday', 'Every weekend day'],
		['MON-FRI', 'Every weekday', 'Every weekday'],
		['SUN-SUN', 'Every Sunday', 'Every day'],
		['SAT-SUN', undefined, 'Every weekend day'],
		['0-7', undefined, 'Every day']
	])('reads weekday %s by cron version', (dow, v1, v2) => {
		const cron = `0 0 9 * * ${dow}`
		expect(describeCron(cron, 'v1')).toBe(v1 && `${v1} at 9:00`)
		expect(describeCron(cron, undefined)).toBe(v1 && `${v1} at 9:00`)
		expect(describeCron(cron, 'v2')).toBe(`${v2} at 9:00`)
	})
})

describe('describeSchedule', () => {
	it('names the zone of a wall-clock time only', () => {
		expect(describeSchedule('0 0 12 * * *', 'v2', 'UTC')).toBe('Every day at 12:00 UTC')
		expect(describeSchedule('0 0 * * * *', 'v2', 'UTC')).toBe('Every hour')
	})
})
