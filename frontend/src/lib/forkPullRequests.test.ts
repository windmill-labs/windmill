import { describe, expect, it } from 'vitest'
import type { BranchPullRequest } from '$lib/gen'
import { pickPullRequest } from './forkPullRequests'

const pr = (number: number, state: BranchPullRequest['state'], updated_at: string) => ({
	number,
	state,
	updated_at,
	title: '',
	url: '',
	base: 'main'
})

describe('pickPullRequest', () => {
	it('prefers an open pull request over a more recently touched merged one', () => {
		const prs = [pr(1, 'merged', '2026-12-10T00:00:00Z'), pr(2, 'open', '2026-12-01T00:00:00Z')]
		expect(pickPullRequest(prs)?.number).toBe(2)
	})

	it('falls back to the most recent one when none is open', () => {
		const prs = [pr(1, 'closed', '2026-12-01T00:00:00Z'), pr(2, 'merged', '2026-12-05T00:00:00Z')]
		expect(pickPullRequest(prs)?.number).toBe(2)
	})
})
