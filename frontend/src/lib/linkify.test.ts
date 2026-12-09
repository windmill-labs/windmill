import { describe, expect, it } from 'vitest'
import { linkifySegments } from './linkify'

const links = (t: string) =>
	linkifySegments(t)
		.filter((s) => s.href)
		.map((s) => s.href)

describe('linkifySegments', () => {
	it('keeps the text around a link and round-trips it', () => {
		const t = 'Create one at https://id.atlassian.com/manage-profile/security/api-tokens'
		expect(linkifySegments(t)).toEqual([
			{ text: 'Create one at ' },
			{
				text: 'https://id.atlassian.com/manage-profile/security/api-tokens',
				href: 'https://id.atlassian.com/manage-profile/security/api-tokens'
			}
		])
	})
	it('drops trailing punctuation and an unopened closing parenthesis', () => {
		expect(links('Keys (https://linear.app/settings/account/security).')).toEqual([
			'https://linear.app/settings/account/security'
		])
		expect(links('e.g. https://demo.docusign.net (sandbox), or https://x.io.')).toEqual([
			'https://demo.docusign.net',
			'https://x.io'
		])
	})
	it('keeps a parenthesis the URL opened', () => {
		expect(links('see https://en.wikipedia.org/wiki/Foo_(bar)')).toEqual([
			'https://en.wikipedia.org/wiki/Foo_(bar)'
		])
	})
	it('leaves placeholders and bare schemes as text', () => {
		expect(links('https://<host>/wapi or https://apigw-<cluster FQDN> or https://')).toEqual([])
	})
	it('never produces markup from the text itself', () => {
		const t = '<img src=x onerror=alert(1)> https://a.io'
		expect(
			linkifySegments(t)
				.map((s) => s.text)
				.join('')
		).toBe(t)
	})
})
