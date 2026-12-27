import type { WorkspaceHierarchyItem } from './workspaceHierarchy'

export interface FamilyLinks {
	/** The row each row below a root was forked from. */
	parent: Map<string, string>
	/** The forks folded under a row. Its dev workspace is listed open, so it is not counted. */
	forks: Map<string, number>
}

/** Links the depth-first rows of `buildWorkspaceHierarchy`: a row's parent is the last row seen
 *  one level up. */
export function familyLinks(hierarchy: WorkspaceHierarchyItem[]): FamilyLinks {
	const parent = new Map<string, string>()
	const forks = new Map<string, number>()
	const path: string[] = []
	for (const h of hierarchy) {
		path.length = h.depth
		const up = path[h.depth - 1]
		if (up) {
			parent.set(h.workspace.id, up)
			if (!h.workspace.is_dev_workspace) forks.set(up, (forks.get(up) ?? 0) + 1)
		}
		path.push(h.workspace.id)
	}
	return { parent, forks }
}

/** The rows of `buildWorkspaceHierarchy` cut into families, each starting at its root. */
export function splitFamilies(hierarchy: WorkspaceHierarchyItem[]): WorkspaceHierarchyItem[][] {
	const families: WorkspaceHierarchyItem[][] = []
	for (const h of hierarchy) {
		if (h.depth === 0 || families.length === 0) families.push([h])
		else families[families.length - 1].push(h)
	}
	return families
}

/** The rows of a family left visible by its fork toggles: the dev workspace is listed open under
 *  production, and a fork waits behind the toggle of the row it was forked from. */
export function unfoldedRows(
	family: WorkspaceHierarchyItem[],
	links: FamilyLinks,
	expanded: ReadonlySet<string>
): WorkspaceHierarchyItem[] {
	const shown = new Set<string>()
	return family.filter((h) => {
		const up = links.parent.get(h.workspace.id)
		const visible = !up || (shown.has(up) && (!!h.workspace.is_dev_workspace || expanded.has(up)))
		if (visible) shown.add(h.workspace.id)
		return visible
	})
}

/** The rows that match a search, each under the ancestors that lead to it so a fork still reads
 *  as part of its family. `rank` holds the matched ids by search rank; the family of the best
 *  match comes first. */
export function searchedRows(
	families: WorkspaceHierarchyItem[][],
	rank: ReadonlyMap<string, number>
): WorkspaceHierarchyItem[] {
	const kept: { best: number; rows: WorkspaceHierarchyItem[] }[] = []
	for (const family of families) {
		const keep = new Set<string>()
		const path: string[] = []
		let best = Infinity
		for (const h of family) {
			path.length = h.depth
			path.push(h.workspace.id)
			const at = rank.get(h.workspace.id)
			if (at !== undefined) {
				path.forEach((id) => keep.add(id))
				best = Math.min(best, at)
			}
		}
		if (keep.size > 0) kept.push({ best, rows: family.filter((h) => keep.has(h.workspace.id)) })
	}
	return kept.sort((a, b) => a.best - b.best).flatMap((f) => f.rows)
}
