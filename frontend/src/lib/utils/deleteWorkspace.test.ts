import { afterEach, beforeEach, expect, it, vi } from 'vitest'

const api = vi.hoisted(() => ({ deleteWorkspace: vi.fn(), existsWorkspace: vi.fn() }))
vi.mock('$lib/gen', () => ({ WorkspaceService: api }))

import { deleteWorkspaceAndWait } from './deleteWorkspace'

beforeEach(() => vi.useFakeTimers())
afterEach(() => vi.useRealTimers())

it('returns only once a deletion running in the background is done', async () => {
	api.deleteWorkspace.mockResolvedValue('its deletion continues in the background')
	api.existsWorkspace.mockResolvedValueOnce(true).mockResolvedValueOnce(false)
	let done = false
	const deletion = deleteWorkspaceAndWait('child').then(() => (done = true))
	await vi.advanceTimersByTimeAsync(3000)
	expect(done).toBe(false)
	await vi.advanceTimersByTimeAsync(3000)
	await deletion
	expect(api.existsWorkspace).toHaveBeenCalledTimes(2)
})
