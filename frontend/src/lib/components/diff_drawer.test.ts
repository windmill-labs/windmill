import { describe, expect, it } from 'vitest'
import { countDiffLines, prepareDiff } from './diff_drawer'

describe('flow diff line counts', () => {
	it('counts a path rename and ignores deployed version IDs', () => {
		const before = prepareDiff({ path: 'f/flows/original', version_id: 1 }, true)
		const after = prepareDiff({ path: 'f/flows/renamed', version_id: 2 }, true)

		expect(countDiffLines(before.metadata, after.metadata)).toEqual({ added: 1, removed: 1 })
	})
})
