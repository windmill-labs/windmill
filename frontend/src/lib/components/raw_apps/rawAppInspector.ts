import type { InspectorElementInfo } from '../copilot/chat/app/core'

const MAX_SELECTOR = 2048
const MAX_NAME = 512

function boundedString(v: unknown, max: number): v is string {
	return typeof v === 'string' && v.length <= max
}

/** `undefined` for an absent field, the string for a bounded one, `false` for anything else. */
function optionalString(v: unknown, max: number): string | undefined | false {
	if (v === undefined || v === null) return undefined
	return boundedString(v, max) ? v : false
}

/**
 * The element a preview reports for an inspector pick, or undefined when the report is
 * not one. The preview runs the app's code, so only the fields the chat reads are kept,
 * each of a bounded size; the rest of the report never reaches the chat.
 */
export function parseInspectorElement(raw: unknown): InspectorElementInfo | undefined {
	if (typeof raw !== 'object' || raw === null) return undefined
	const r = raw as Record<string, unknown>
	if (!boundedString(r.path, MAX_SELECTOR) || r.path === '') return undefined
	if (typeof r.tagName !== 'string' || !/^[A-Za-z][A-Za-z0-9-]{0,63}$/.test(r.tagName))
		return undefined
	const id = optionalString(r.id, MAX_NAME)
	// The preview sends the full class list, which utility-class styling can push past the
	// bound; only its first class is shown, so cut it rather than drop the pick.
	const className = optionalString(
		typeof r.className === 'string' ? r.className.slice(0, MAX_NAME) : r.className,
		MAX_NAME
	)
	if (id === false || className === false) return undefined
	return { path: r.path, tagName: r.tagName, id, className }
}
