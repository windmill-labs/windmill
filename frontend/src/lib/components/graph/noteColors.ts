// Note color definitions with Tailwind classes for light and dark mode
export enum NoteColor {
	YELLOW = 'yellow',
	BLUE = 'blue',
	GREEN = 'green',
	PURPLE = 'purple',
	PINK = 'pink',
	ORANGE = 'orange',
	RED = 'red',
	CYAN = 'cyan',
	LIME = 'lime',
	GRAY = 'gray'
}

export interface NoteColorConfig {
	background: string
	backgroundLight: string
	outline: string
	outlineHover: string
	text: string
	hover: string
}

// Color configurations for each note color with dark mode support
export const NOTE_COLORS: Record<NoteColor, NoteColorConfig> = {
	[NoteColor.YELLOW]: {
		background: 'bg-yellow-200 dark:bg-yellow-900',
		backgroundLight: 'bg-yellow-400/5 dark:bg-yellow-600/5',
		outline: 'outline-yellow-200 dark:outline-yellow-900',
		outlineHover: 'outline-yellow-300/60 dark:outline-yellow-600/60',
		text: 'text-yellow-900 dark:text-yellow-100',
		hover: 'hover:bg-yellow-200 dark:hover:bg-yellow-800'
	},
	[NoteColor.BLUE]: {
		background: 'bg-blue-100 dark:bg-blue-950',
		backgroundLight: 'bg-blue-400/5 dark:bg-blue-600/5',
		outline: 'outline-blue-100 dark:outline-blue-950',
		outlineHover: 'outline-blue-300/60 dark:outline-blue-600/60',
		text: 'text-blue-900 dark:text-blue-100',
		hover: 'hover:bg-blue-200 dark:hover:bg-blue-800'
	},
	[NoteColor.GREEN]: {
		background: 'bg-green-200 dark:bg-green-900',
		backgroundLight: 'bg-green-400/5 dark:bg-green-600/5',
		outline: 'outline-green-200 dark:outline-green-900',
		outlineHover: 'outline-green-300/60 dark:outline-green-600/60',
		text: 'text-green-900 dark:text-green-100',
		hover: 'hover:bg-green-200 dark:hover:bg-green-800'
	},
	[NoteColor.PURPLE]: {
		background: 'bg-purple-200 dark:bg-purple-900',
		backgroundLight: 'bg-purple-400/5 dark:bg-purple-600/5',
		outline: 'outline-purple-200 dark:outline-purple-900',
		outlineHover: 'outline-purple-300/60 dark:outline-purple-600/60',
		text: 'text-purple-900 dark:text-purple-100',
		hover: 'hover:bg-purple-200 dark:hover:bg-purple-800'
	},
	[NoteColor.PINK]: {
		background: 'bg-pink-200 dark:bg-pink-900',
		backgroundLight: 'bg-pink-400/5 dark:bg-pink-600/5',
		outline: 'outline-pink-200 dark:outline-pink-900',
		outlineHover: 'outline-pink-300/60 dark:outline-pink-600/60',
		text: 'text-pink-900 dark:text-pink-100',
		hover: 'hover:bg-pink-200 dark:hover:bg-pink-800'
	},
	[NoteColor.ORANGE]: {
		background: 'bg-orange-200 dark:bg-orange-900',
		backgroundLight: 'bg-orange-400/5 dark:bg-orange-600/5',
		outline: 'outline-orange-200 dark:outline-orange-900',
		outlineHover: 'outline-orange-300/60 dark:outline-orange-600/60',
		text: 'text-orange-900 dark:text-orange-100',
		hover: 'hover:bg-orange-200 dark:hover:bg-orange-800'
	},
	[NoteColor.RED]: {
		background: 'bg-red-200 dark:bg-red-900',
		backgroundLight: 'bg-red-400/5 dark:bg-red-600/5',
		outline: 'outline-red-200 dark:outline-red-900',
		outlineHover: 'outline-red-300/60 dark:outline-red-600/60',
		text: 'text-red-900 dark:text-red-100',
		hover: 'hover:bg-red-200 dark:hover:bg-red-800'
	},
	[NoteColor.CYAN]: {
		background: 'bg-cyan-200 dark:bg-cyan-900',
		backgroundLight: 'bg-cyan-400/5 dark:bg-cyan-600/5',
		outline: 'outline-cyan-200 dark:outline-cyan-900',
		outlineHover: 'outline-cyan-300/60 dark:outline-cyan-600/60',
		text: 'text-cyan-900 dark:text-cyan-100',
		hover: 'hover:bg-cyan-200 dark:hover:bg-cyan-800'
	},
	[NoteColor.LIME]: {
		background: 'bg-lime-200 dark:bg-lime-900',
		backgroundLight: 'bg-lime-400/5 dark:bg-lime-600/5',
		outline: 'outline-lime-200 dark:outline-lime-900',
		outlineHover: 'outline-lime-300/60 dark:outline-lime-600/60',
		text: 'text-lime-900 dark:text-lime-100',
		hover: 'hover:bg-lime-200 dark:hover:bg-lime-800'
	},
	[NoteColor.GRAY]: {
		background: 'bg-gray-200 dark:bg-gray-800',
		backgroundLight: 'bg-gray-400/5 dark:bg-gray-600/5',
		outline: 'outline-gray-200 dark:outline-gray-800',
		outlineHover: 'outline-gray-300/60 dark:outline-gray-600/60',
		text: 'text-gray-900 dark:text-gray-100',
		hover: 'hover:bg-gray-200 dark:hover:bg-gray-700'
	}
}

/** The note colors in picker order. */
export const NOTE_COLOR_LIST: NoteColor[] = Object.values(NoteColor)

// A note renders its text as markdown, and the prose stack sets body, heading and
// strong colors directly on those elements — which would beat the note color the
// wrapper only passes down by inheritance, and leave the render mismatched against
// the textarea shown while editing. Pin every descendant back to the note color.
// Arbitrary value, not `text-inherit`: this config replaces the color palette outright and
// defines no `inherit` key, so the named utility would be silently generated as nothing.
// (Kept as a literal: Tailwind's scanner reads class names verbatim from this file.)
export const NOTE_TEXT_COLOR_OVERRIDE = '[&_*]:!text-[inherit]'

// Color swatch colors for the picker (solid colors for the palette dots)
export const NOTE_COLOR_SWATCHES: Record<NoteColor, string> = {
	[NoteColor.YELLOW]: 'bg-yellow-400',
	[NoteColor.BLUE]: 'bg-blue-400',
	[NoteColor.GREEN]: 'bg-green-400',
	[NoteColor.PURPLE]: 'bg-purple-400',
	[NoteColor.PINK]: 'bg-pink-400',
	[NoteColor.ORANGE]: 'bg-orange-400',
	[NoteColor.RED]: 'bg-red-400',
	[NoteColor.CYAN]: 'bg-cyan-400',
	[NoteColor.LIME]: 'bg-lime-400',
	[NoteColor.GRAY]: 'bg-gray-400'
}

// Default note color
export const DEFAULT_NOTE_COLOR = NoteColor.GREEN
export const DEFAULT_GROUP_NOTE_COLOR = NoteColor.BLUE

/**
 * Get the next available color that's not in the used colors set
 * Cycles through all available colors in order
 */
export function getNextAvailableColor(usedColors: Set<NoteColor>): NoteColor {
	const allColors = Object.values(NoteColor)

	// Find first unused color
	for (const color of allColors) {
		if (!usedColors.has(color)) {
			return color
		}
	}

	// If all colors are used, return the default
	return DEFAULT_GROUP_NOTE_COLOR
}

// Minimum note size constraints
export const MIN_NOTE_WIDTH = 275
export const MIN_NOTE_HEIGHT = 60
