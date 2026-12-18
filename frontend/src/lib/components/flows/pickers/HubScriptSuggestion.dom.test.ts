import { flushSync, mount, tick, unmount } from 'svelte'
import { expect, it, onTestFinished, vi } from 'vitest'
import { clickOutside } from '$lib/utils'
import HubScriptSuggestion from './HubScriptSuggestion.svelte'

function openSuggestion(kind: 'approval' | 'trigger') {
	vi.stubGlobal(
		'ResizeObserver',
		class {
			observe() {}
			disconnect() {}
		}
	)
	const onGenerate = vi.fn()
	const picker = document.body.appendChild(document.createElement('div'))
	const suggestion = mount(HubScriptSuggestion, {
		target: picker,
		props: {
			kind,
			integration: 'Slack',
			query: 'Ask the release manager',
			suggest: true,
			aiLanguages: ['python3'],
			onGenerate
		}
	})
	flushSync()
	const trigger = picker.querySelector<HTMLButtonElement>('[aria-label="Ask AI to write it"]')!
	trigger.click()
	flushSync()
	const prompt = document.getElementById(trigger.getAttribute('aria-controls')!)!
	onTestFinished(async () => {
		await unmount(suggestion)
		prompt.remove()
		picker.remove()
		vi.unstubAllGlobals()
	})
	return { picker, trigger, input: prompt.querySelector('textarea')!, onGenerate }
}

it('keeps the integration and step type when submitting a scoped search with Enter', () => {
	const { input, onGenerate } = openSuggestion('approval')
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
})

it('keeps the scheduled poll picker open when editing or dismissing the AI prompt', async () => {
	const { picker, trigger, input } = openSuggestion('trigger')
	await tick()
	expect(picker.contains(input)).toBe(false)
	const dismissPicker = vi.fn()
	const outside = clickOutside(picker, { onClickOutside: dismissPicker })
	document.addEventListener('keydown', dismissPicker)
	onTestFinished(() => {
		outside.destroy()
		document.removeEventListener('keydown', dismissPicker)
	})

	input.click()
	expect(trigger.getAttribute('aria-expanded')).toBe('true')
	input.dispatchEvent(new KeyboardEvent('keydown', { key: 'Escape', bubbles: true }))
	await tick()
	expect(trigger.getAttribute('aria-expanded')).toBe('false')
	expect(dismissPicker).not.toHaveBeenCalled()
})
