import { afterEach, describe, expect, it } from 'vitest'
import { triggerablesByAi } from '../sharedChatState.svelte'
import { actionToConfirm } from './core'
import { triggerableByAI } from '$lib/actions/triggerableByAI.svelte'

describe('actionToConfirm', () => {
	const registered: { destroy: () => void }[] = []
	function register(options: Parameters<typeof triggerableByAI>[1]) {
		const element = { setAttribute() {}, removeAttribute() {} } as unknown as HTMLElement
		registered.push(triggerableByAI(element, options))
	}
	afterEach(() => registered.splice(0).forEach((r) => r.destroy()))

	it('confirms a component that acts, showing its registered description', () => {
		register({ id: 'row-Archive', description: 'Archive', callback: () => {} })
		expect(actionToConfirm('row-Archive')).toBe('Archive')
	})

	it('lets navigation, and components with nothing to trigger, run without a card', () => {
		register({ id: 'home', description: 'Home', callback: () => {}, navigation: true })
		register({ id: 'editor', description: 'Component to edit a flow' })
		expect(actionToConfirm('home')).toBeUndefined()
		expect(actionToConfirm('editor')).toBeUndefined()
		expect(triggerablesByAi['home'].navigation).toBe(true)
	})

	it('has nothing to confirm for an id no component registered', () => {
		expect(actionToConfirm('missing')).toBeUndefined()
		expect(actionToConfirm(undefined)).toBeUndefined()
	})
})
