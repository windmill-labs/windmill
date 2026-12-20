import { describe, expect, it } from 'vitest'
import { describeTriggerSchedule, getLightConfig } from '$lib/components/triggers/utils'
import { flowTriggers, startLabel } from './flowTriggers'

describe('trigger overview', () => {
	it('does not present the default entries of an undeployed flow as live triggers', () => {
		expect(
			flowTriggers([{ type: 'webhook' }, { type: 'default_email' }], {
				chat: false,
				deployed: false
			})
		).toBe('Manual')
	})

	it('shows the saved local time of a new schedule without implying it is active', () => {
		const draftConfig = {
			enabled: false,
			schedule: '0 0 9 * * mon,tue,wed,thu,fri',
			timezone: 'Europe/Paris'
		}
		expect(
			flowTriggers([{ type: 'schedule', isDraft: true, draftConfig }], {
				chat: false,
				deployed: false
			})
		).toBe('Draft · Every weekday at 9:00 Europe/Paris')
	})

	it('shows when a schedule runs without describing a disabled schedule as running', () => {
		const schedule = { schedule: '0 0 9 * * *', timezone: 'UTC' }
		const summary = (enabled: boolean) =>
			flowTriggers(
				[{ type: 'schedule', lightConfig: getLightConfig('schedule', { ...schedule, enabled }) }],
				{ chat: false, deployed: true }
			)
		expect(summary(true)).toBe('Every day at 9:00 UTC')
		expect(summary(false)).toBe('Schedule (disabled)')
	})

	it('only reads numeric weekday 1 as Monday with an explicit v2 schedule', () => {
		for (const cron_version of ['v1', undefined, 'v2']) {
			const draftConfig = { schedule: '0 0 9 * * 1', timezone: 'UTC', cron_version }
			const expected = cron_version === 'v2' ? 'Every Monday at 9:00 UTC' : undefined
			const lightConfig = getLightConfig('schedule', draftConfig)
			expect(describeTriggerSchedule({ type: 'schedule', lightConfig })).toBe(expected)
			expect(describeTriggerSchedule({ type: 'schedule', draftConfig })).toBe(expected)
		}
	})

	it('distinguishes draft triggers and edits without displaying connection details', () => {
		const draftConfig = { url: 'wss://example.test/stream?token=private' }
		expect(
			flowTriggers(
				[
					{ type: 'webhook' },
					{ type: 'websocket', isDraft: true, draftConfig },
					{ type: 'websocket', draftConfig }
				],
				{ chat: false, deployed: true }
			)
		).toBe('WebSocket (draft), WebSocket (modified), Webhook')
	})
})

describe('start node label', () => {
	it('names only the triggers someone added, and keeps draft state and time zone for the tooltip', () => {
		const builtIn = [{ type: 'webhook' }, { type: 'default_email' }, { type: 'cli' }] as const
		expect(startLabel([...builtIn], true).label).toBe('Manual, webhook or email')

		const draftConfig = { schedule: '0 0 9 * * *', timezone: 'Europe/Paris', enabled: false }
		expect(
			startLabel([...builtIn, { type: 'schedule', isDraft: true, draftConfig }], false)
		).toEqual({
			label: 'Every day at 9:00',
			detail: 'Draft · Every day at 9:00 Europe/Paris'
		})
	})
})
