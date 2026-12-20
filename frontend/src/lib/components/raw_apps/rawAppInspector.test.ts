import { describe, expect, it } from 'vitest'
import { parseInspectorElement } from './rawAppInspector'

const pick = {
	path: 'main > button.primary',
	tagName: 'BUTTON',
	id: null,
	className: 'primary',
	rect: { top: 1, left: 2, width: 30, height: 10 },
	html: '<button class="primary">Go</button>',
	textContent: 'Go',
	styles: { color: 'red' }
}

describe('parseInspectorElement', () => {
	it('keeps only the fields of an element pick', () => {
		expect(parseInspectorElement({ ...pick, extra: 'x' })).toEqual({
			path: pick.path,
			tagName: 'BUTTON',
			id: undefined,
			className: 'primary',
			rect: pick.rect,
			html: pick.html,
			textContent: 'Go',
			styles: { color: 'red' }
		})
	})

	it('refuses reports of the wrong shape or size', () => {
		for (const bad of [
			null,
			'button',
			{ ...pick, path: '' },
			{ ...pick, path: 'a'.repeat(5000) },
			{ ...pick, tagName: 'div onclick' },
			{ ...pick, html: 'a'.repeat(60_000) },
			{ ...pick, textContent: { toString: () => 'x' } },
			{ ...pick, rect: { top: 1, left: 2, width: 'wide', height: 1 } },
			{ ...pick, styles: ['color'] },
			{ ...pick, styles: { color: 'a'.repeat(5000) } }
		]) {
			expect(parseInspectorElement(bad)).toBeUndefined()
		}
	})
})
