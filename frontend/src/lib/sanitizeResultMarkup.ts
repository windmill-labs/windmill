import DOMPurify from 'dompurify'
import {
	cssHasInstanceApiUrl,
	isInstanceApiSubresource,
	srcsetHasInstanceApiUrl,
	SUBRESOURCE_ATTRIBUTES
} from './instanceApiUrl'

let purifier: ReturnType<typeof DOMPurify> | undefined

/**
 * DOMPurify for html and svg results, which also drops every subresource address that reaches
 * this instance's API (see `instanceApiUrl.ts`). Its own instance, so the hook does not reach
 * the other callers of DOMPurify.
 */
function resultPurifier() {
	if (purifier) return purifier
	const p = DOMPurify(window)
	p.addHook('uponSanitizeAttribute', (node, data) => {
		const base = window.location.href
		const name = data.attrName.toLowerCase()
		const value = data.attrValue
		const tag = node.nodeName.toLowerCase()
		const fetched =
			(SUBRESOURCE_ATTRIBUTES as readonly string[]).includes(name) ||
			(name === 'href' && tag !== 'a' && tag !== 'area')
		if (
			(fetched && isInstanceApiSubresource(value, base)) ||
			(name === 'srcset' && srcsetHasInstanceApiUrl(value, base)) ||
			(name === 'style' && cssHasInstanceApiUrl(value, base))
		) {
			data.keepAttr = false
		}
	})
	p.addHook('uponSanitizeElement', (node, data) => {
		if (data.tagName === 'style' && cssHasInstanceApiUrl(node.textContent ?? '', window.location.href)) {
			node.textContent = ''
		}
	})
	purifier = p
	return p
}

export function sanitizeResultMarkup(markup: string): string {
	return resultPurifier().sanitize(markup)
}
