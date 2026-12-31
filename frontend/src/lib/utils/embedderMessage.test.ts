import { describe, expect, it } from 'vitest'
import { isFromEmbedder } from './embedderMessage'

const self = {} as Window
const parent = {} as Window
const other = {} as Window
const ownOrigin = 'https://wm.example'

describe('isFromEmbedder', () => {
	it('accepts a same-origin embedder', () => {
		expect(
			isFromEmbedder(
				{ source: parent, origin: ownOrigin },
				{ self, parent, ownOrigin, hasUrlToken: false }
			)
		).toBe(true)
	})

	it('accepts a cross-origin embedder only when the page carries a url token', () => {
		const event = { source: parent, origin: 'vscode-webview://abc' }
		expect(isFromEmbedder(event, { self, parent, ownOrigin, hasUrlToken: true })).toBe(true)
		expect(isFromEmbedder(event, { self, parent, ownOrigin, hasUrlToken: false })).toBe(false)
	})

	it('ignores messages from windows other than the embedder', () => {
		expect(
			isFromEmbedder(
				{ source: other, origin: 'https://elsewhere.example' },
				{ self, parent, ownOrigin, hasUrlToken: true }
			)
		).toBe(false)
	})

	it('ignores everything when the page is not embedded', () => {
		expect(
			isFromEmbedder(
				{ source: self, origin: ownOrigin },
				{ self, parent: self, ownOrigin, hasUrlToken: true }
			)
		).toBe(false)
	})
})
