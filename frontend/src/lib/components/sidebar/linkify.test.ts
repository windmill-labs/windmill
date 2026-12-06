import { describe, expect, it } from 'vitest'
import { splitLinks } from './linkify'

describe('splitLinks', () => {
	it('links parenthesised http urls and keeps the rest as text', () => {
		expect(splitLinks('see (https://example.com/a?b=1) now')).toEqual([
			{ kind: 'text', value: 'see (' },
			{ kind: 'link', href: 'https://example.com/a?b=1' },
			{ kind: 'text', value: ') now' }
		])
	})

	it('keeps markup in the message as plain text', () => {
		const text = 'script not found at name u/a/<img src=x onerror=alert(1)>'
		expect(splitLinks(text)).toEqual([{ kind: 'text', value: text }])
	})

	it('does not link other schemes', () => {
		expect(splitLinks('(javascript:alert(1))')).toEqual([
			{ kind: 'text', value: '(javascript:alert(1))' }
		])
	})

	it('handles empty input', () => {
		expect(splitLinks(undefined)).toEqual([])
		expect(splitLinks('')).toEqual([])
	})
})
