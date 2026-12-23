import { beforeEach, describe, expect, it, vi } from 'vitest'
import { applyViewerDarkMode, onEmbedTheme, setAppDarkMode } from './publicAppApi'

const isDark = () => document.documentElement.classList.contains('dark')

describe('theme of the sandboxed app viewer', () => {
	beforeEach(() => {
		delete window.__wmEmbedDark
		setAppDarkMode(undefined)
		vi.stubGlobal('matchMedia', () => ({ matches: true }))
	})

	it("follows the embedding page's theme over the OS one, and its changes", () => {
		applyViewerDarkMode()
		expect(isDark()).toBe(true)

		onEmbedTheme(false)
		expect(isDark()).toBe(false)
		applyViewerDarkMode()
		expect(isDark()).toBe(false)

		onEmbedTheme(true)
		expect(isDark()).toBe(true)
	})

	it('leaves an app that sets its own theme alone', () => {
		setAppDarkMode(false)
		document.documentElement.classList.remove('dark')
		onEmbedTheme(true)
		expect(isDark()).toBe(false)
	})
})
