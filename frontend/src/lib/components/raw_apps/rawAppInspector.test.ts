import { describe, expect, it } from 'vitest'
import { parseInspectorElement } from './rawAppInspector'

// A pick of an <h1> as the ui_builder preview (getElementInfo) posts it.
const pick = {
	tagName: 'h1',
	id: null,
	className: null,
	selector: 'h1',
	path: '#root > main.app > header.hero > h1',
	rect: { x: 20, y: 0, width: 692, height: 42 },
	text: 'Welcome, admin',
	attributes: { class: '' },
	styles: { display: 'block', color: 'rgb(0, 0, 0)' },
	innerHTML: 'Welcome, admin',
	outerHTML: '<h1 class="">Welcome, admin</h1>'
}

describe('parseInspectorElement', () => {
	it("accepts the preview's pick and keeps only the fields the chat reads", () => {
		expect(parseInspectorElement(pick)).toEqual({
			path: pick.path,
			tagName: 'h1',
			id: undefined,
			className: undefined
		})
	})

	it('cuts a long class list instead of dropping the pick', () => {
		const className = 'inline-flex ' + 'x'.repeat(600)
		expect(parseInspectorElement({ ...pick, className })?.className).toBe(className.slice(0, 512))
	})

	it('refuses reports of the wrong shape or size', () => {
		for (const bad of [
			null,
			'button',
			{ ...pick, path: '' },
			{ ...pick, path: 'a'.repeat(5000) },
			{ ...pick, tagName: 'div onclick' },
			{ ...pick, id: 'a'.repeat(600) },
			{ ...pick, className: { toString: () => 'x' } }
		]) {
			expect(parseInspectorElement(bad)).toBeUndefined()
		}
	})
})
