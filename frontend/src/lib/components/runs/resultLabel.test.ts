import { expect, it } from 'vitest'
import type { Job } from '$lib/gen'
import { jobResultLabel, jobScope } from './resultLabel'

it('distinguishes a step tested alone from a script test at the same path', () => {
	const preview = {
		type: 'CompletedJob',
		job_kind: 'preview',
		success: true,
		script_path: 'f/lib/tax'
	} as Job
	const step = { ...preview, args: { _FLOW_PATH: 'f/team/orders' } }
	expect(jobScope(preview)).toBeUndefined()
	expect(jobScope(step)).toBe('Step')
	expect(jobScope({ ...preview, job_kind: 'flowpreview' })).toBe('Flow')
	expect(jobResultLabel(preview)).toBe('Result')
	expect(jobResultLabel(step)).toBe('Step result')
	expect(jobResultLabel({ ...step, type: 'CompletedJob', success: false } as Job)).toBe(
		'Step error'
	)
	expect(jobResultLabel(step, 'Tool')).toBe('Tool result')
})
