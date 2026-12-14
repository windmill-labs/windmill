import type { LabelColor } from '$lib/gen'

/** The pickable colors, in the order the swatch grid lays them out. */
export const LABEL_COLORS: readonly LabelColor[] = [
	'yellow',
	'blue',
	'green',
	'purple',
	'pink',
	'orange',
	'red',
	'cyan',
	'lime',
	'gray'
] as const

/** Solid swatches for the color picker. */
export const LABEL_COLOR_SWATCHES: Record<LabelColor, string> = {
	yellow: 'bg-yellow-400',
	blue: 'bg-blue-400',
	green: 'bg-green-400',
	purple: 'bg-purple-400',
	pink: 'bg-pink-400',
	orange: 'bg-orange-400',
	red: 'bg-red-400',
	cyan: 'bg-cyan-400',
	lime: 'bg-lime-400',
	gray: 'bg-gray-400'
}

/**
 * A label's color shows on its tag icon only, and its chip draws no background: the tag is what
 * marks it as a label. The fill keeps the hue readable at 10–12px, where a bare outline of
 * yellow or lime fades into the page. Hovering the chip strengthens the fill and, in dark mode,
 * lightens the outline.
 */
const LABEL_ICON_COLORS: Record<LabelColor, string> = {
	yellow:
		'text-yellow-500 fill-yellow-400/40 group-hover/label:fill-yellow-400/70 dark:group-hover/label:text-yellow-400',
	blue: 'text-blue-500 fill-blue-400/40 group-hover/label:fill-blue-400/70 dark:group-hover/label:text-blue-400',
	green:
		'text-green-500 fill-green-400/40 group-hover/label:fill-green-400/70 dark:group-hover/label:text-green-400',
	purple:
		'text-purple-500 fill-purple-400/40 group-hover/label:fill-purple-400/70 dark:group-hover/label:text-purple-400',
	pink: 'text-pink-500 fill-pink-400/40 group-hover/label:fill-pink-400/70 dark:group-hover/label:text-pink-400',
	orange:
		'text-orange-500 fill-orange-400/40 group-hover/label:fill-orange-400/70 dark:group-hover/label:text-orange-400',
	red: 'text-red-500 fill-red-400/40 group-hover/label:fill-red-400/70 dark:group-hover/label:text-red-400',
	cyan: 'text-cyan-500 fill-cyan-400/40 group-hover/label:fill-cyan-400/70 dark:group-hover/label:text-cyan-400',
	lime: 'text-lime-500 fill-lime-400/40 group-hover/label:fill-lime-400/70 dark:group-hover/label:text-lime-400',
	gray: 'text-gray-400 fill-gray-400/40 group-hover/label:fill-gray-400/70 dark:group-hover/label:text-gray-300'
}

/** Classes for a label's tag icon. An uncolored label's icon takes the chip's text color. */
export function labelIconClass(color: LabelColor | undefined): string {
	return color ? LABEL_ICON_COLORS[color] : ''
}

/**
 * Classes for a chip that draws a label's icon: hovering it brings its text to the emphasis
 * color, and its icon's hover classes key on the `group/label` named here.
 */
export const LABEL_CHIP_HOVER = 'group/label hover:text-emphasis'
