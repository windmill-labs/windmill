import { expect, it } from 'vitest'
import { runnableIdFromPath } from './runnableId'

it('allocates a free backend id after sanitizing the workspace path', () => {
	const runnables = { run_2_jobs: {}, run_2_jobs_2: {}, a: {} }
	expect(runnableIdFromPath('f/ops/2-jobs', runnables)).toBe('run_2_jobs_3')
	expect(runnableIdFromPath('f/ops/delete', runnables)).toBe('a_2')
	expect(runnableIdFromPath('f/ops/constructor', runnables)).toBe('constructor_2')
})

it('names linked Hub flows from their summary while preserving workspace path names', () => {
	const summary = 'Sync CRM / Contacts'
	expect(runnableIdFromPath('hub/flows/21', { sync_crm_contacts: {} }, summary)).toBe(
		'sync_crm_contacts_2'
	)
	expect(runnableIdFromPath('f/ops/sync', {}, summary)).toBe('sync')
})
