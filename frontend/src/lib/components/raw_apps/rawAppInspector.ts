import type { InspectorElementInfo } from '../copilot/chat/app/core'

const MAX_SELECTOR = 2048
const MAX_NAME = 512
const MAX_HTML = 50_000
const MAX_TEXT = 20_000
const MAX_STYLES = 1000
const MAX_STYLE_VALUE = 2048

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
 * not one. The preview runs the app's code, so the report is rebuilt from the expected
 * fields only, each of a bounded size, before it reaches the chat as context.
 */
export function parseInspectorElement(raw: unknown): InspectorElementInfo | undefined {
	if (typeof raw !== 'object' || raw === null) return undefined
	const r = raw as Record<string, unknown>
	if (!boundedString(r.path, MAX_SELECTOR) || r.path === '') return undefined
	if (typeof r.tagName !== 'string' || !/^[A-Za-z][A-Za-z0-9-]{0,63}$/.test(r.tagName))
		return undefined
	if (!boundedString(r.html, MAX_HTML)) return undefined
	const id = optionalString(r.id, MAX_NAME)
	const className = optionalString(r.className, MAX_NAME)
	const textContent = optionalString(r.textContent, MAX_TEXT)
	if (id === false || className === false || textContent === false) return undefined
	const rect = r.rect
	if (typeof rect !== 'object' || rect === null) return undefined
	const { top, left, width, height } = rect as Record<string, unknown>
	const numbers = [top, left, width, height]
	if (!numbers.every((n) => typeof n === 'number' && Number.isFinite(n))) return undefined
	if (typeof r.styles !== 'object' || r.styles === null || Array.isArray(r.styles)) return undefined
	const entries = Object.entries(r.styles)
	if (entries.length > MAX_STYLES) return undefined
	const styles: Record<string, string> = {}
	for (const [k, v] of entries) {
		if (!boundedString(k, MAX_NAME) || !boundedString(v, MAX_STYLE_VALUE)) return undefined
		styles[k] = v
	}
	return {
		path: r.path,
		tagName: r.tagName,
		id,
		className,
		rect: { top, left, width, height } as InspectorElementInfo['rect'],
		html: r.html,
		textContent,
		styles
	}
}
