import type { LinkPreview } from '../linkPreview'
import type { Route, ServiceIcon } from './types'

/** `add-options-field` → `Add options field`; undefined for an empty or id-only slug. */
export function slugTitle(slug: string | undefined): string | undefined {
	if (!slug) return undefined
	const text = slug.replace(/[-_+]+/g, ' ').trim()
	// A hex word with no digit (`face`, `decade`) is a word, not an id.
	if (!text || /^(?=.*\d)[0-9a-f]+$/i.test(text)) return undefined
	return text.charAt(0).toUpperCase() + text.slice(1)
}

/** The page title with a ` - Product` or ` | Product` suffix removed, or undefined when it is
 * one of `generic` (a sign-in page, the product's home title). */
export function pageTitle(
	preview: LinkPreview,
	suffix: RegExp,
	generic: RegExp = /^$/
): string | undefined {
	const title = preview.title?.replace(suffix, '').trim()
	return title && !generic.test(title) ? title : undefined
}

/** The page title of a page whose `og:title` is its own, with nothing to strip. */
export function ownTitle(preview: LinkPreview, generic?: RegExp): string | undefined {
	return pageTitle(preview, /$^/, generic)
}

/** A help-center article slug, `360001234-How-to-reset`, as a title. */
export function articleTitle(slug: string | undefined): string | undefined {
	return slugTitle(slug?.replace(/^\d+-?/, ''))
}

export function formatTimestamp(seconds: number): string {
	return new Date(seconds * 1000).toLocaleString(undefined, {
		dateStyle: 'medium',
		timeStyle: 'short'
	})
}

/** The path's segments, decoded. */
export function segments(url: URL): string[] {
	return url.pathname
		.split('/')
		.filter(Boolean)
		.map((p) => {
			try {
				return decodeURIComponent(p)
			} catch {
				return p
			}
		})
}

/** The path segment that follows `word`. */
export function segmentAfter(url: URL, word: string): string | undefined {
	const parts = segments(url)
	const i = parts.indexOf(word)
	return i >= 0 ? parts[i + 1] : undefined
}

/** `table[key]` for a key read from a URL, which may be `constructor` or `__proto__`. */
export function own<T>(table: Record<string, T>, key: string | undefined): T | undefined {
	return key !== undefined && Object.hasOwn(table, key) ? table[key] : undefined
}

export function isNumber(s: string | undefined): s is string {
	return !!s && /^\d+$/.test(s)
}

/** A card naming only the kind of item, for URLs that carry nothing readable. */
export function noun(
	icon: ServiceIcon,
	product: string,
	title: string,
	perSubdomain = false
): Route['card'] {
	return ({ subdomain }) => ({
		icon,
		context: perSubdomain ? `${product} · ${subdomain}` : product,
		title
	})
}
