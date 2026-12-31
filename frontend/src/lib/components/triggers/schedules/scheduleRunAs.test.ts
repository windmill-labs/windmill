import { describe, expect, it } from 'vitest'
import { keepsRunAs } from './scheduleRunAs'

// The server decides by the same rule (`runs_the_same`), over the stored row's nulls.
describe('keepsRunAs', () => {
	const stored = {
		schedule: '0 0 * * * *',
		script_path: 'f/a/b',
		is_flow: false,
		args: null,
		retry: null,
		on_failure: 'script/f/a/handler',
		on_failure_times: null,
		on_failure_extra_args: { slack: 'f/a/other_token' },
		on_recovery: null,
		on_recovery_extra_args: null
	}
	const form = {
		...stored,
		args: {},
		retry: undefined,
		on_failure_times: 1,
		on_failure_exact: false,
		on_recovery: undefined,
		on_recovery_times: 1,
		on_recovery_extra_args: {}
	}

	it('keeps it when only the timing or the form spelling of unset differs', () => {
		expect(keepsRunAs({ ...form, schedule: '0 0 3 * * *', summary: 's' }, stored)).toBe(true)
	})

	it('does not when what runs changes, or the stored schedule is unknown', () => {
		for (const change of [
			{ args: { x: 1 } },
			{ on_failure_times: 2 },
			// The form rewrites a handler's settings on load.
			{ on_failure_extra_args: { slack: 'f/slack_bot/bot_token' } },
			{ on_recovery: 'script/f/a/handler' }
		]) {
			expect(keepsRunAs({ ...form, ...change }, stored)).toBe(false)
		}
		expect(keepsRunAs(form, undefined)).toBe(false)
	})
})
