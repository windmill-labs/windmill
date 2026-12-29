import { flushSync, mount, unmount } from 'svelte'
import { fromStore, writable } from 'svelte/store'
import { expect, it, onTestFinished, vi } from 'vitest'
import WorkspaceScriptPickerQuick from './WorkspaceScriptPickerQuick.svelte'

it('updates the first mixed-search result before Enter can select the previous match', async () => {
	const target = document.createElement('div')
	const query = fromStore(writable('first'))
	const pick = vi.fn()
	const picker = mount(WorkspaceScriptPickerQuick, {
		target,
		props: {
			workspace: 'test',
			kind: 'all',
			includeTriggers: true,
			showFlows: true,
			refreshCount: 0,
			showAll: vi.fn(),
			get filter() {
				return query.current
			},
			workspaceAgents: {
				items: ['first', 'second'].map((path) => ({ kind: 'agent', path, summary: '' })),
				loading: false,
				failed: false,
				pick
			}
		}
	})
	onTestFinished(() => unmount(picker))
	const first = () => target.querySelector<HTMLButtonElement>('[data-step-result]')
	await vi.waitFor(() => expect(first()?.textContent).toContain('first'))
	flushSync(() => (query.current = 'second'))
	first()?.click()
	expect(pick).toHaveBeenCalledWith('second')
})
