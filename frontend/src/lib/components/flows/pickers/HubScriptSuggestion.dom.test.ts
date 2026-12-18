import { flushSync, mount, unmount } from 'svelte'
import { expect, it, vi } from 'vitest'
import HubScriptSuggestion from './HubScriptSuggestion.svelte'

it('keeps the integration and step type when submitting a scoped search with Enter', async () => {
	vi.stubGlobal(
		'ResizeObserver',
		class {
			observe() {}
			disconnect() {}
		}
	)
	const onGenerate = vi.fn()
	const suggestion = mount(HubScriptSuggestion, {
		target: document.body,
		props: {
			kind: 'approval',
			integration: 'Slack',
			query: 'Ask the release manager',
			suggest: true,
			aiLanguages: ['python3'],
			onGenerate
		}
	})
	try {
		flushSync()
		document.querySelector<HTMLButtonElement>('[aria-label="Ask AI to write it"]')!.click()
		flushSync()
		const input = document.querySelector('textarea')!
		expect(input.value).toBe('Ask the release manager')
		const enter = (shiftKey: boolean) =>
			input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, shiftKey }))
		enter(true)
		expect(onGenerate).not.toHaveBeenCalled()
		enter(false)
		expect(onGenerate).toHaveBeenCalledExactlyOnceWith(
			'python3',
			expect.stringMatching(/approval.*Python.*Slack[\s\S]*Ask the release manager/)
		)
	} finally {
		await unmount(suggestion)
		vi.unstubAllGlobals()
	}
})
