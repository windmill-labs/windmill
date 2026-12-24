import { describe, expect, it } from 'vitest'
import { countDiffLines, prepareDiff, summarizeDiff } from './diff_drawer'

describe('flow diff line counts', () => {
	it('counts a path rename and ignores deployed version IDs', () => {
		const before = prepareDiff({ path: 'f/flows/original', version_id: 1 }, true)
		const after = prepareDiff({ path: 'f/flows/renamed', version_id: 2 }, true)

		expect(countDiffLines(before.metadata, after.metadata)).toEqual({ added: 1, removed: 1 })
	})

	it('ignores step locks, which only the deployed side carries', () => {
		const step = (content: string, lock?: string) => ({
			path: 'f/a',
			value: { modules: [{ id: 'a', value: { type: 'rawscript', content, lock } }] }
		})
		const before = prepareDiff(step('return 1', 'pg@8\npg-pool@3\n'), true)
		const after = prepareDiff(step('return 2'), true)
		expect(countDiffLines(before.metadata, after.metadata)).toEqual({ added: 1, removed: 1 })
	})
})

describe('script diff line counts', () => {
	it('counts source changes alongside metadata changes', () => {
		const before = prepareDiff({ summary: 'Before', content: 'return 1\n' })
		const after = prepareDiff({ summary: 'After', content: 'return 2\n' })
		expect(summarizeDiff(before, after)).toEqual({ counts: { added: 2, removed: 2 } })
		expect(summarizeDiff(before, before)).toBeUndefined()
	})
})
