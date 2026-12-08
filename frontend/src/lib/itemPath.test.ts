import { describe, expect, it } from 'vitest'
import { isItemPath, isMintedDraftPath, isWorkspaceItemPath } from './itemPath'

// Every path the backend's `proper_id` rule stores, and app paths stored without it.
const STORED_PATHS = [
	'u/admin/script',
	'f/folder/sub/flow-1',
	'g/all/x',
	'u/usér/nom',
	'f/日本/スクリプト',
	'u/a/é',
	'u/a/ⓐ',
	'f/apps/my app',
	'f/apps/v1.2',
	'u/a/..b'
]

describe('isItemPath', () => {
	it('accepts item paths, hashes and job ids', () => {
		for (const p of ['', ...STORED_PATHS, 'abc123', 'hub/123/x']) {
			expect(isItemPath(p), p).toBe(true)
		}
	})

	it('rejects control characters a URL parser would drop', () => {
		expect(isItemPath('u/a/.\n.')).toBe(false)
		expect(isItemPath('u/a/b\tc')).toBe(false)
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

describe('isWorkspaceItemPath', () => {
	it('accepts every stored path and refuses other shapes', () => {
		for (const p of STORED_PATHS) expect(isWorkspaceItemPath(p), p).toBe(true)
		for (const p of ['u/a', 'x/a/b', 'u/../b', 'u/a/b?c', '../u/a/b']) {
			expect(isWorkspaceItemPath(p), p).toBe(false)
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
