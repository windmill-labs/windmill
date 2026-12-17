import { describe, expect, it } from 'vitest'
import { nonAdminFolderWriteAccess } from './utils'

const rule = (pattern: string, allow: string) => ({ pattern, allow })

describe('nonAdminFolderWriteAccess', () => {
	it('is writable on a public storage or one without rules', () => {
		expect(nonAdminFolderWriteAccess({ public_resource: true }, undefined, 'site')?.writable).toBe(
			true
		)
		expect(nonAdminFolderWriteAccess({}, undefined, 'site')?.writable).toBe(true)
	})

	it('reads a per-member rule as reaching every member', () => {
		const lfs = { advanced_permissions: [rule('u/{username}/**', 'read,write')] }
		expect(nonAdminFolderWriteAccess(lfs, undefined, 'u/alice/site')?.writable).toBe(true)
		expect(nonAdminFolderWriteAccess(lfs, undefined, 'site')?.writable).toBe(false)
		expect(nonAdminFolderWriteAccess(lfs, undefined, '/u/alice/site/')?.writable).toBe(true)
	})

	it('lets the first rule covering the folder decide', () => {
		const denyFirst = {
			advanced_permissions: [rule('site/**', 'read,list'), rule('**', 'read,write')]
		}
		expect(nonAdminFolderWriteAccess(denyFirst, undefined, 'site')?.writable).toBe(false)
		// A deny on a subfolder leaves the rest of the folder to the broad grant.
		const partialDeny = {
			advanced_permissions: [rule('site/private/**', 'read'), rule('**', 'read,write')]
		}
		expect(nonAdminFolderWriteAccess(partialDeny, undefined, 'site')?.writable).toBe(true)
		// The bucket root holds every member's own prefix.
		const own = { advanced_permissions: [rule('u/{username}/**', 'write'), rule('**', 'read')] }
		expect(nonAdminFolderWriteAccess(own, undefined, '/')?.writable).toBe(true)
	})

	it('reads the named secondary storage', () => {
		const lfs = { secondary_storage: { other: { public_resource: true } } } as any
		expect(nonAdminFolderWriteAccess(lfs, 'other', 'site')?.writable).toBe(true)
		expect(nonAdminFolderWriteAccess(lfs, 'missing', 'site')).toBeUndefined()
	})
})
