import { describe, expect, it } from 'vitest'
import { confinedSubpath, localImportUrl } from './confinedPath'

const ROOT = 'http://localhost/api/scripts_u/tokened_raw/ws/tok'

describe('localImportUrl', () => {
	it('resolves relative imports next to the script', () => {
		expect(localImportUrl(ROOT, 'u/admin/main', './helper')).toBe(ROOT + '/u/admin/helper')
		expect(localImportUrl(ROOT, 'u/admin/main', '../other/lib')).toBe(ROOT + '/u/other/lib')
		expect(localImportUrl(ROOT, 'f/folder/main', '/f/shared/util')).toBe(ROOT + '/f/shared/util')
	})

	it('refuses imports that climb above the root', () => {
		expect(localImportUrl(ROOT, 'u/admin/main', '/../../../w/x/jobs')).toBeUndefined()
		expect(localImportUrl(ROOT, 'u/admin/main', '../../../../w/x')).toBeUndefined()
	})

	it('keeps query and fragment characters in the file name', () => {
		expect(localImportUrl(ROOT, 'u/admin/main', '/u/a/b?x=1#')).toBe(ROOT + '/u/a/b%3Fx=1%23')
		expect(localImportUrl(ROOT, 'u/admin/main', '/u/%2e%2e/%2e%2e')).toBe(
			ROOT + '/u/%252e%252e/%252e%252e'
		)
	})
})

describe('confinedSubpath', () => {
	it('normalizes package file paths', () => {
		expect(confinedSubpath('/dist/index.d.ts')).toBe('/dist/index.d.ts')
		expect(confinedSubpath('/dist/./a/../b.d.ts')).toBe('/dist/b.d.ts')
		expect(confinedSubpath('/../../../file')).toBeUndefined()
		expect(confinedSubpath('/a\\..\\b')).toBe('/a%5C..%5Cb')
	})
})
