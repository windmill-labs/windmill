import { flushSync, mount, unmount } from 'svelte'
import { expect, it, onTestFinished, vi } from 'vitest'
import ConfirmationModal from './ConfirmationModal.svelte'

it('leaves Enter on Cancel to the button instead of confirming the action', () => {
	const onConfirmed = vi.fn()
	const modal = mount(ConfirmationModal, {
		target: document.body,
		props: { open: true, title: 'Delete branch', confirmationText: 'Delete', onConfirmed }
	})
	onTestFinished(() => unmount(modal))
	flushSync()

	const dialog = document.querySelector<HTMLElement>('[role="dialog"]')!
	const cancel = Array.from(dialog.querySelectorAll('button')).find((b) =>
		b.textContent?.includes('Cancel')
	)!
	const enter = () => new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })
	cancel.focus()
	expect(cancel.dispatchEvent(enter())).toBe(true)
	expect(onConfirmed).not.toHaveBeenCalled()

	dialog.focus()
	dialog.dispatchEvent(enter())
	expect(onConfirmed).toHaveBeenCalledOnce()
})
