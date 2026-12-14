import DOMPurify from 'dompurify'
import {
	actingLinkTarget,
	cssHasActingApiUrl,
	DROPPED_IMAGE_TEXT,
	isActingInstanceApiUrl,
	isOtherSiteAddress,
	srcsetHasActingApiUrl,
	SUBRESOURCE_ATTRIBUTES
} from './instanceApiUrl'

let purifier: ReturnType<typeof DOMPurify> | undefined

/** A form in a result posts only to another site, which the viewer's session does not reach:
 * any other form is unwrapped, its inputs, buttons and selects kept for display. */
const RESULT_CONFIG = { FORBID_ATTR: ['form'] }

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
	const linkTitles = new WeakMap<Element, string>()
	const reloads = new WeakSet<Element>()
	p.addHook('uponSanitizeAttribute', (node, data) => {
		const base = window.location.href
		const name = data.attrName.toLowerCase()
		const value = data.attrValue
		const tag = node.nodeName.toLowerCase()
		if (name === 'action' || name === 'formaction') {
			if (!isOtherSiteAddress(value, base)) data.keepAttr = false
			return
		}
		const link = (name === 'href' || name === 'xlink:href') && (tag === 'a' || tag === 'area')
		if (link && isActingInstanceApiUrl(value, base)) {
			const target = actingLinkTarget(value, base)
			if (target.href === undefined) {
				data.keepAttr = false
				if (target.title) linkTitles.set(node, target.title)
			} else {
				data.attrValue = target.href
				if (target.reload) reloads.add(node)
			}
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
		const title = linkTitles.get(node)
		if (title !== undefined) node.setAttribute('title', title)
		if (reloads.has(node)) node.setAttribute('data-sveltekit-reload', '')
		// Outside a kept form, a submit control would submit whatever form of the page the result
		// is rendered in.
		const control = node.nodeName === 'BUTTON' || node.nodeName === 'INPUT'
		if (control && !node.parentElement?.closest('form')) {
			const type = (node.getAttribute('type') ?? '').toLowerCase()
			if (node.nodeName === 'BUTTON' || type === 'submit' || type === 'image') {
				node.setAttribute('type', 'button')
			}
		}
	})
	p.addHook('uponSanitizeElement', (node, data) => {
		if (data.tagName === 'form') {
			const action = (node as Element).getAttribute?.('action')
			data.allowedTags.form = !!action && isOtherSiteAddress(action, window.location.href)
		}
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
