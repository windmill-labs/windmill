import { writable } from 'svelte/store'
import { expect, it, vi } from 'vitest'
import { Triggers } from './triggers.svelte'

it('keeps the open trigger selected until it is removed, then returns to the list', () => {
	const triggers = new Triggers([{ type: 'webhook' }, { type: 'default_email' }])
	const counts = writable()
	const first = triggers.addDraftTrigger(counts, 'schedule')
	triggers.selectedTriggerIndex = triggers.addDraftTrigger(counts, 'schedule')
	const open = triggers.selectedTrigger

	triggers.deleteTrigger(counts, first)
	expect(triggers.selectedTrigger).toBe(open)
	triggers.deleteTrigger(counts, first)
	expect(triggers.selectedTriggerIndex).toBeUndefined()
	expect(triggers.triggers.map((t) => t.type)).toEqual(['webhook', 'default_email'])
})

it('keeps edits to a deployed schedule out of the runnable draft, even alongside a new trigger', () => {
	const save = vi.fn()
	const triggers = new Triggers([], undefined, save)
	const counts = writable()
	const path = 'u/me/flow'
	const live = { path, script_path: path, schedule: '0 0 8 * * *' }
	triggers.updateTriggers([live], 'schedule')
	expect(save).not.toHaveBeenCalled()

	const edit = { schedule: '0 0 9 * * *', timezone: 'Europe/Paris' }
	triggers.setDraftConfig(0, edit)
	triggers.updateTriggers([live], 'schedule')
	expect(triggers.triggers[0].draftConfig).toEqual(edit)
	expect(triggers.getDraftTriggersSnapshot()).toBeUndefined()
	expect(save).not.toHaveBeenCalled()
	const added = triggers.addDraftTrigger(counts, 'http', undefined, { route_path: 'expenses' })
	expect(save).toHaveBeenLastCalledWith([
		expect.objectContaining({ type: 'http', draftConfig: { route_path: 'expenses' } })
	])
	triggers.deleteTrigger(counts, added)
	expect(save).toHaveBeenLastCalledWith(undefined)
})
