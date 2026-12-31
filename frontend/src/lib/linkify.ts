/**
 * Splits plain text into text and link segments, for rendering through the template rather
 * than `{@html}`. A URL ends at whitespace, a quote or angle bracket, and drops trailing
 * sentence punctuation (and a closing parenthesis it didn't open). A URL running into a
 * `<placeholder>` is left as text, since it is a template rather than an address.
 */
export function linkifySegments(text: string): { text: string; href?: string }[] {
	const out: { text: string; href?: string }[] = []
	let last = 0
	for (const m of text.matchAll(/https?:\/\/[^\s<>"'`]+/g)) {
		let url = m[0]
		while (/[.,;:!?)\]]$/.test(url)) {
			if (url.endsWith(')') && url.split('(').length > url.split(')').length - 1) break
			url = url.slice(0, -1)
		}
		const end = m.index + url.length
		if (url.endsWith('://') || text[m.index + m[0].length] === '<') continue
		if (m.index > last) out.push({ text: text.slice(last, m.index) })
		out.push({ text: url, href: url })
		last = end
	}
	if (last < text.length) out.push({ text: text.slice(last) })
	return out
}
