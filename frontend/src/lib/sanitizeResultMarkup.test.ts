// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { sanitizeResultMarkup } from './sanitizeResultMarkup'

const run = '/api/w/demo/jobs/run/p/u/admin/s'

describe('sanitizeResultMarkup', () => {
	it('shows a form result without the form', () => {
		const out = sanitizeResultMarkup(
			`<form method="post" action="${run}"><input name="a" value="1"><button formaction="${run}">Go</button></form>`
		)
		expect(out).not.toContain('<form')
		expect(out).not.toContain('action')
		expect(out).toContain('<input name="a" value="1">')
		expect(out).toContain('<button type="button">Go</button>')
	})

	it('keeps a link to a run as text and other links as links', () => {
		const out = sanitizeResultMarkup(
			`<a href="${run}?x=1">run</a><a href="/scripts/get/u/a/b">page</a><a href="https://example.com">site</a>`
		)
		expect(out).not.toContain(`href="${run}`)
		expect(out).toContain('Not a link: it would act on this instance')
		expect(out).toContain('href="/scripts/get/u/a/b"')
		expect(out).toContain('href="https://example.com"')
	})

	it('drops SVG references to a run', () => {
		const out = sanitizeResultMarkup(
			`<svg><rect filter="url(${run}#f)" mask="url(#m)"></rect><a href="${run}"><text>t</text></a></svg>`
		)
		expect(out).not.toContain('filter=')
		expect(out).not.toContain('href=')
		expect(out).toContain('mask="url(#m)"')
	})
})
