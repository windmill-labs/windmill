import { describe, it, expect } from 'vitest'
import type { Job } from '$lib/gen'
import { getRelevantFields } from './JobDetailFieldConfig'

function hashField(job_kind: Job['job_kind'], script_path: string) {
	const job = { job_kind, script_path, script_hash: '0000000000000004' } as Job
	const field = getRelevantFields(job).find((f) => f.field === 'script_hash')!
	return { label: field.label, value: field.getValue(job), href: field.getHref?.(job, 'w') }
}

describe('script_hash field', () => {
	it('shows a flow run its version, linked to that version', () => {
		expect(hashField('flow', 'u/me/flow')).toEqual({
			label: 'Version',
			value: '4',
			href: '/flows/get/u/me/flow?workspace=w&version=4'
		})
	})

	it('does not take the id of a loop or branch body for a flow version', () => {
		expect(hashField('flownode', 'u/me/flow/loop-0')).toEqual({
			label: 'Hash',
			value: '0000000000000004',
			href: null
		})
	})
})
