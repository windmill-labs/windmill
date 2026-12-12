import { on } from 'svelte/events'

/**
 * An attachment that handles keydown on the element itself. In a dropdown or popover
 * portalled out of the app root, Svelte runs an `onkeydown` attribute from its listener on
 * `document`, where `stopPropagation` cannot hold a key back from melt's own `document`
 * listener: an Escape meant for a list would also close the popover around it.
 */
export function keydownHere(handler: (e: KeyboardEvent) => void) {
	return (node: HTMLElement) => on(node, 'keydown', handler)
}
