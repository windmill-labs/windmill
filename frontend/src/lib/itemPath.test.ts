import { describe, expect, it } from 'vitest'
import { isItemPath, isMintedDraftPath } from './itemPath'

describe('isItemPath', () => {
	it('accepts item paths, hashes and job ids', () => {
		for (const p of ['', 'u/admin/script', 'f/folder/sub/flow-1', 'abc123', 'hub/123/x']) {
			expect(isItemPath(p), p).toBe(true)
		}
	})

	it('rejects empty and dot segments and URL delimiters', () => {
		for (const p of [
			'u/../../settings',
			'u/./a',
			'/u/a',
			'u//a',
			'u/a/',
			'u/a?x=1',
			'u/a#x',
			'u/a%2e'
		]) {
			expect(isItemPath(p), p).toBe(false)
		}
	})
})

describe('isMintedDraftPath', () => {
	it('accepts only what mintDraftPath produces', () => {
		expect(isMintedDraftPath('u/alice/draft_0f1e2d3c_4b5a_4978_8695_a4b3c2d1e0f9')).toBe(true)
		expect(isMintedDraftPath('u/alice/my_script')).toBe(false)
		expect(isMintedDraftPath('f/folder/draft_0f1e2d3c_4b5a_4978_8695_a4b3c2d1e0f9')).toBe(false)
	})
})
