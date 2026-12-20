import type { Attachment } from 'svelte/attachments'
import { tabbable } from 'tabbable'

export function createDialogFocus(
	hostActive: () => boolean,
	topmost: () => boolean = hostActive
): Attachment<HTMLElement> {
	return (node) => {
		let previous = document.activeElement
		// The menu that opened this dialog may still have its focus trap through the first frame.
		let frame = requestAnimationFrame(() => {
			frame = requestAnimationFrame(() => {
				if (!node.isConnected || !hostActive() || node.contains(document.activeElement)) return
				if (document.activeElement !== document.body) previous = document.activeElement
				node.focus({ preventScroll: true })
			})
		})
		function cycle(event: KeyboardEvent) {
			if (event.key !== 'Tab' || event.defaultPrevented || !topmost()) return
			const items = tabbable(node)
			const active = document.activeElement
			if (items.length && active !== node && active !== (event.shiftKey ? items[0] : items.at(-1)))
				return
			event.preventDefault()
			const dest = event.shiftKey ? items.at(-1) : items[0]
			const target = dest ?? node
			target.focus()
		}
		node.addEventListener('keydown', cycle)
		return () => {
			cancelAnimationFrame(frame)
			node.removeEventListener('keydown', cycle)
			if (
				previous instanceof HTMLElement &&
				previous.isConnected &&
				(document.activeElement === document.body || node.contains(document.activeElement))
			) {
				previous.focus({ preventScroll: true })
			}
		}
	}
}
