import DOMPurify from 'dompurify'
import {
	cssHasActingApiUrl,
	DROPPED_IMAGE_TEXT,
	isActingInstanceApiUrl,
	srcsetHasActingApiUrl,
	SUBRESOURCE_ATTRIBUTES
} from './instanceApiUrl'

let purifier: ReturnType<typeof DOMPurify> | undefined

/**
 * DOMPurify for html and svg results, which also drops every subresource address of an API
 * route that acts on a GET (see `instanceApiUrl.ts`), and says so in place of such an image. Its
 * own instance, so the hooks do not reach the other callers of DOMPurify.
 */
function resultPurifier() {
	if (purifier) return purifier
	const p = DOMPurify(window)
	const dropped = new WeakSet<Element>()
	p.addHook('uponSanitizeAttribute', (node, data) => {
		const base = window.location.href
		const name = data.attrName.toLowerCase()
		const value = data.attrValue
		const tag = node.nodeName.toLowerCase()
		const fetched =
			(SUBRESOURCE_ATTRIBUTES as readonly string[]).includes(name) ||
			(name === 'href' && tag !== 'a' && tag !== 'area')
		if (
			(fetched && isActingInstanceApiUrl(value, base)) ||
			(name === 'srcset' && srcsetHasActingApiUrl(value, base)) ||
			(name === 'style' && cssHasActingApiUrl(value, base))
		) {
			data.keepAttr = false
			dropped.add(node)
		}
	})
	p.addHook('afterSanitizeAttributes', (node) => {
		if (dropped.has(node) && node.nodeName === 'IMG') node.setAttribute('alt', DROPPED_IMAGE_TEXT)
	})
	p.addHook('uponSanitizeElement', (node, data) => {
		if (data.tagName === 'style' && cssHasActingApiUrl(node.textContent ?? '', window.location.href)) {
			node.textContent = ''
		}
	})
	purifier = p
	return p
}

export function sanitizeResultMarkup(markup: string): string {
	return resultPurifier().sanitize(markup)
}
