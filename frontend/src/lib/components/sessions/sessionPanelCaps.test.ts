import { describe, expect, it } from 'vitest'
import { LIST_GAP_PX, TOGGLE_PX, panelRowCaps } from './sessionPanelCaps'

describe('panelRowCaps', () => {
	it('shares the room evenly, so a long list does not push the others out', () => {
		const lists = [
			{ count: 40, rowPx: 20 },
			{ count: 40, rowPx: 20 }
		]
		// One row each, both toggles and the gap, then 4 more rows.
		const room = 2 * 20 + 2 * TOGGLE_PX + LIST_GAP_PX + 4 * 20
		expect(panelRowCaps(lists, room)).toEqual([3, 3])
	})

	it('gives a short list all its rows and the rest to the long one', () => {
		const lists = [
			{ count: 2, rowPx: 20 },
			{ count: 40, rowPx: 20 }
		]
		const room = 2 * 20 + 2 * TOGGLE_PX + LIST_GAP_PX + 6 * 20
		// The short list's last row frees its toggle line, which the long list then uses.
		expect(panelRowCaps(lists, room)).toEqual([2, 7])
	})

	it('keeps one row per list when there is no room, and none for an empty list', () => {
		expect(
			panelRowCaps(
				[
					{ count: 5, rowPx: 20 },
					{ count: 0, rowPx: 20 }
				],
				0
			)
		).toEqual([1, 0])
	})
})
