export type LinkifyPart = { kind: 'text'; value: string } | { kind: 'link'; href: string }

// Only URLs wrapped in parentheses are turned into links, matching how alert messages quote them.
const URL_IN_PARENS = /\((https?:\/\/[^\s)]+)\)/g

export function splitLinks(text: string | undefined | null): LinkifyPart[] {
	const source = text ?? ''
	const parts: LinkifyPart[] = []
	let last = 0
	for (const match of source.matchAll(URL_IN_PARENS)) {
		const href = match[1]
		const start = match.index! + 1
		if (!isHttpUrl(href)) continue
		if (start > last) parts.push({ kind: 'text', value: source.slice(last, start) })
		parts.push({ kind: 'link', href })
		last = start + href.length
	}
	if (last < source.length) parts.push({ kind: 'text', value: source.slice(last) })
	return parts
}

function isHttpUrl(value: string): boolean {
	try {
		const url = new URL(value)
		return url.protocol === 'http:' || url.protocol === 'https:'
	} catch {
		return false
	}
}
