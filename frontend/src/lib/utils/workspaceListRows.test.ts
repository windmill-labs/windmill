import { describe, expect, it } from 'vitest'

import { buildWorkspaceHierarchy } from './workspaceHierarchy'
import { familyLinks, searchedRows, splitFamilies, unfoldedRows } from './workspaceListRows'
import type { UserWorkspace } from '../stores'

function ws(id: string, parent?: string, extra: Partial<UserWorkspace> = {}): UserWorkspace {
	return { id, name: id, username: 'u', parent_workspace_id: parent, disabled: false, ...extra }
}

const hierarchy = buildWorkspaceHierarchy([
	ws('acme'),
	ws('acme-dev', 'acme', { is_dev_workspace: true }),
	ws('fork-a', 'acme-dev'),
	ws('fork-b', 'acme-dev'),
	ws('fork-c', 'acme'),
	ws('beta')
])
const links = familyLinks(hierarchy)
const [acme, beta] = splitFamilies(hierarchy)
const ids = (rows: { workspace: UserWorkspace }[]) => rows.map((r) => r.workspace.id)

describe('unfoldedRows', () => {
	it('lists the dev workspace open and folds forks under the row they were forked from', () => {
		expect(ids(unfoldedRows(acme, links, new Set()))).toEqual(['acme', 'acme-dev'])
		expect(ids(unfoldedRows(acme, links, new Set(['acme-dev'])))).toEqual([
			'acme',
			'acme-dev',
			'fork-a',
			'fork-b'
		])
		expect(ids(unfoldedRows(acme, links, new Set(['acme'])))).toEqual([
			'acme',
			'acme-dev',
			'fork-c'
		])
	})

	it('counts forks without the dev workspace', () => {
		expect(links.forks.get('acme')).toBe(1)
		expect(links.forks.get('acme-dev')).toBe(2)
	})
})

describe('searchedRows', () => {
	it('keeps the ancestors of a match and puts the family of the best match first', () => {
		const rank = new Map([
			['beta', 1],
			['fork-b', 0]
		])
		expect(ids(searchedRows([acme, beta], rank))).toEqual(['acme', 'acme-dev', 'fork-b', 'beta'])
	})
})
