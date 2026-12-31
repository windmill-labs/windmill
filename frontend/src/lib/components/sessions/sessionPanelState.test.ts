import { describe, it, expect, vi } from 'vitest'

const { storeLocalSetting } = vi.hoisted(() => ({ storeLocalSetting: vi.fn() }))
vi.mock('$lib/utils', async (orig) => ({
	...(await orig<typeof import('$lib/utils')>()),
	getLocalSetting: () => undefined,
	storeLocalSetting
}))

import { SessionPanelState } from './sessionPanelState.svelte'

function panel(input: { docked: boolean; onScreen: boolean }) {
	return new SessionPanelState({
		docked: () => input.docked,
		onScreen: () => input.onScreen,
		hasContent: () => true
	})
}

describe('SessionPanelState', () => {
	it('shares the docked choice, which only the session on screen may change', () => {
		const shown = { docked: true, onScreen: true }
		const background = { docked: true, onScreen: false }
		const a = panel(shown)
		const b = panel(background)

		// Docked panels start open and are drawn in every mounted session; only the one on
		// screen is visible.
		expect([a.drawn, a.visible]).toEqual([true, true])
		expect([b.drawn, b.visible]).toEqual([true, false])

		b.setOpen(false)
		expect(a.drawn).toBe(true)
		expect(storeLocalSetting).not.toHaveBeenCalled()

		a.setOpen(false)
		expect(b.drawn).toBe(false)
		expect(storeLocalSetting).toHaveBeenCalledWith('session-panel-open', 'false')
		a.setOpen(true)
	})

	it('keeps a floating panel to its own session, closed until opened', () => {
		const a = panel({ docked: false, onScreen: true })
		const b = panel({ docked: false, onScreen: true })
		storeLocalSetting.mockClear()

		expect(a.drawn).toBe(false)
		a.toggle()
		expect([a.visible, b.drawn]).toEqual([true, false])
		expect(storeLocalSetting).not.toHaveBeenCalled()
	})
})
