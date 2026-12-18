/** One list of the session panel's "In this session" group, as the room it takes. */
export type PanelList = {
	count: number
	rowPx: number
	/** Height it takes besides its rows, such as the edits' Review button. */
	extraPx?: number
}

/** The "Show N more" line under a list that is cut. */
export const TOGGLE_PX = 24
/** The space between two lists. */
export const LIST_GAP_PX = 12

/**
 * How many rows each list shows before its "Show N more", so that together they fit in
 * `roomPx`. Rows are handed out one per list in turn: the lists share the room evenly,
 * and a long list cannot push the others out of sight. Every list keeps one row, even
 * when the room is smaller than that; the group scrolls then.
 */
export function panelRowCaps(lists: PanelList[], roomPx: number): number[] {
	const caps = lists.map((l) => Math.min(l.count, 1))
	const present = lists.filter((l) => l.count > 0)
	let used =
		LIST_GAP_PX * Math.max(0, present.length - 1) +
		present.reduce((sum, l) => sum + (l.extraPx ?? 0) + l.rowPx + (l.count > 1 ? TOGGLE_PX : 0), 0)
	let grew = true
	while (grew) {
		grew = false
		lists.forEach((l, i) => {
			if (caps[i] === 0 || caps[i] >= l.count) return
			// The last row shown lets the list drop its "Show N more" line.
			const cost = l.rowPx - (caps[i] + 1 === l.count ? TOGGLE_PX : 0)
			if (used + cost > roomPx) return
			caps[i] += 1
			used += cost
			grew = true
		})
	}
	return caps
}
