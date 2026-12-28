import { createSubscriber } from 'svelte/reactivity'

let ctx: CanvasRenderingContext2D | null | undefined

/** Rendered width of `text` at `rem` in the page font, or a rough guess without a DOM. */
export function textWidth(text: string, rem: number): number {
	if (typeof document === 'undefined') return text.length * rem * 16 * 0.6
	ctx ??= document.createElement('canvas').getContext('2d')
	const root = parseFloat(getComputedStyle(document.documentElement).fontSize) || 16
	if (!ctx) return text.length * rem * root * 0.6
	const body = getComputedStyle(document.body)
	ctx.font = `${rem * root}px ${body.fontFamily}`
	const spacing = parseFloat(body.letterSpacing) || 0
	return ctx.measureText(text).width + spacing * text.length
}

/**
 * Call in a `$derived` or `$effect` that uses `textWidth` to run it again when a web font finishes
 * loading: until then the text is measured, and shown, in the fallback font.
 */
export const trackFontLoads = createSubscriber((update) => {
	document.fonts?.addEventListener('loadingdone', update)
	return () => document.fonts?.removeEventListener('loadingdone', update)
})
