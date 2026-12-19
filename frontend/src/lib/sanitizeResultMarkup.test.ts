// @vitest-environment jsdom
import { describe, expect, it } from 'vitest'
import { sanitizeResultMarkup } from './sanitizeResultMarkup'

const run = '/api/w/demo/jobs/run/p/u/admin/s'

describe('sanitizeResultMarkup', () => {
	it('keeps only forms that post to another site', () => {
		const local = sanitizeResultMarkup(
			`<form method="post" action="${run}"><input name="a" value="1"><button formaction="${run}">Go</button><input type="submit"></form>`
		)
		expect(local).not.toContain('<form')
		expect(local).not.toContain('action')
		expect(local).toContain('<input name="a" value="1">')
		expect(local).toContain('<button type="button">Go</button>')
		expect(local).toContain('<input type="button">')

		const other = sanitizeResultMarkup(
			`<form method="post" action="https://example.com/f"><button formaction="${run}">Send</button></form>`
		)
		expect(other).toContain('<form method="post" action="https://example.com/f">')
		expect(other).toContain('<button>Send</button>')
	})

	it('keeps run and approval links, and keeps other acting links as text', () => {
		const out = sanitizeResultMarkup(
			`<a href="${run}?x=1">run</a>` +
				`<a href="/api/w/demo/jobs_u/resume/j1/2/sig?approver=bob">approve</a>` +
				`<a href="/api/auth/logout">out</a>` +
				`<a href="/scripts/get/u/a/b">page</a><a href="https://example.com">site</a>`
		)
		expect(out).toContain(`href="${run}?x=1" data-sveltekit-reload=""`)
		expect(out).toContain(
			'href="/api/w/demo/jobs_u/resume/j1/2/sig?approver=bob" data-sveltekit-reload=""'
		)
		expect(out).not.toContain('href="/api/auth/logout"')
		expect(out).toContain('Not a link: it would act on this instance')
		expect(out).toContain('href="/scripts/get/u/a/b"')
		expect(out).toContain('href="https://example.com"')
	})

	it('drops SVG references to a run', () => {
		const out = sanitizeResultMarkup(
			`<svg><rect filter="url(${run}#f)" mask="url(#m)"></rect></svg>`
		)
		expect(out).not.toContain('filter=')
		expect(out).toContain('mask="url(#m)"')
	})
})
