import DOMPurify from 'dompurify'
import {
	cssHasActingApiUrl,
	DROPPED_IMAGE_TEXT,
	droppedLinkTitle,
	isActingInstanceApiUrl,
	srcsetHasActingApiUrl,
	SUBRESOURCE_ATTRIBUTES
} from './instanceApiUrl'

let purifier: ReturnType<typeof DOMPurify> | undefined

/** A result is shown, not submitted: no form, and nothing that names where a form goes. Inputs,
 * buttons and selects stay for display (a checkbox in a table, a disabled field). */
const RESULT_CONFIG = {
	FORBID_TAGS: ['form'],
	FORBID_ATTR: ['action', 'method', 'form', 'formaction', 'formmethod', 'formenctype', 'formtarget']
}

/**
 * DOMPurify for html and svg results, which also drops every subresource address of an API
 * route that acts on a GET (see `instanceApiUrl.ts`), and says so in place of such an image,
 * and leaves a link to such a route as its text. Its own instance, so the hooks do not reach the
 * other callers of DOMPurify.
 */
function resultPurifier() {
	if (purifier) return purifier
	const p = DOMPurify(window)
	const dropped = new WeakSet<Element>()
	const droppedLinks = new WeakMap<Element, string>()
	p.addHook('uponSanitizeAttribute', (node, data) => {
		const base = window.location.href
		const name = data.attrName.toLowerCase()
		const value = data.attrValue
		const tag = node.nodeName.toLowerCase()
		const link = (name === 'href' || name === 'xlink:href') && (tag === 'a' || tag === 'area')
		if (link && isActingInstanceApiUrl(value, base)) {
			data.keepAttr = false
			droppedLinks.set(node, value)
			return
		}
		const fetched =
			(SUBRESOURCE_ATTRIBUTES as readonly string[]).includes(name) || (name === 'href' && !link)
		if (
			(fetched && isActingInstanceApiUrl(value, base)) ||
			(name === 'srcset' && srcsetHasActingApiUrl(value, base)) ||
			// `style`, and SVG presentation attributes that take a `url()`: `filter`, `mask`,
			// `clip-path`, `fill`, `stroke`, `marker-*`.
			(/url\(|\\|['"]/i.test(value) && cssHasActingApiUrl(value, base))
		) {
			data.keepAttr = false
			dropped.add(node)
		}
	})
	p.addHook('afterSanitizeAttributes', (node) => {
		if (dropped.has(node) && node.nodeName === 'IMG') node.setAttribute('alt', DROPPED_IMAGE_TEXT)
		const href = droppedLinks.get(node)
		if (href !== undefined) node.setAttribute('title', droppedLinkTitle(href))
		if (node.nodeName === 'BUTTON') node.setAttribute('type', 'button')
	})
	p.addHook('uponSanitizeElement', (node, data) => {
		if (
			data.tagName === 'style' &&
			cssHasActingApiUrl(node.textContent ?? '', window.location.href)
		) {
			node.textContent = ''
		}
	})
	purifier = p
	return p
}

export function sanitizeResultMarkup(markup: string): string {
	return resultPurifier().sanitize(markup, RESULT_CONFIG) as string
}
