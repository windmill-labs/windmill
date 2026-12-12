import type { BadgeColor } from '$lib/components/common/badge/model'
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

/** Solid dots for the picker. */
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
 * What an uncolored label looks like where the caller names no style of its own: the blue
 * chip labels have always had in the label editors.
 */
export const DEFAULT_LABEL_BADGE_COLOR: BadgeColor = 'blue'

/**
 * `fallback` is the call site's own uncolored style (item rows draw labels `subtle`), so a
 * workspace that never picks a color sees each surface unchanged.
 */
export function labelBadgeColor(
	color: LabelColor | undefined,
	fallback: BadgeColor = DEFAULT_LABEL_BADGE_COLOR
): BadgeColor {
	return color ?? fallback
}
