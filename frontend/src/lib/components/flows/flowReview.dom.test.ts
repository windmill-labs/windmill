import { flushSync, mount, unmount } from 'svelte'
import { expect, it, onTestFinished, vi } from 'vitest'
import { createState } from '$lib/svelte5Utils.svelte'
import { createFlowDiffManager } from './flowDiffManager.svelte'
import {
	createBranchOneModule,
	createExtendedOpenFlow,
	createForloopModule,
	createFlowStore,
	createRawScriptModule
} from './flowDiff.testUtils'

vi.mock('../copilot/chat/shared', () => ({ SPECIAL_MODULE_IDS: { INPUT: 'Input' } }))

function startReview(
	baseline: ReturnType<typeof createExtendedOpenFlow>,
	proposed: typeof baseline
) {
	const instance = mount(() => ({ manager: createFlowDiffManager() }), {
		target: document.createElement('div')
	})
	onTestFinished(() => unmount(instance))
	const { manager } = instance
	const store = createState(createFlowStore(baseline))
	const finish = manager.beginAiEdit(store)
	store.val = proposed
	finish()
	flushSync()
	return { manager, store }
}

function reviewFixture(empty = false) {
	const flow = (limit: number, recipient: string, log: string) =>
		createExtendedOpenFlow({
			modules: [
				createBranchOneModule(
					'gate',
					[],
					[{ expr: `amount > ${limit}`, modules: [createRawScriptModule('email', recipient)] }]
				),
				createRawScriptModule('log', log)
			]
		})
	const baseline = empty
		? createExtendedOpenFlow({ modules: [] })
		: flow(100, 'original', 'old log')
	return { ...startReview(baseline, flow(250, 'proposed', 'new log')), flow }
}

it('shows only child IDs in a settings diff and the actual edits in the child diff', () => {
	const { manager } = reviewFixture()
	const settings = manager.moduleDiff('gate')
	expect(settings?.original).toMatchObject({
		value: { branches: [{ expr: 'amount > 100', modules: ['email'] }] }
	})
	expect(settings?.current).toMatchObject({
		value: { branches: [{ expr: 'amount > 250', modules: ['email'] }] }
	})
	expect(settings?.focus?.rows).toMatchObject([{ before: 'amount > 100', after: 'amount > 250' }])
	expect(manager.moduleDiff('email')?.focus?.code).toMatchObject({
		before: 'original',
		after: 'proposed'
	})
})

it('keeps a condition independently, protects the corrected child and reopens the last decision', () => {
	const { manager, store, flow } = reviewFixture()
	store.val = flow(250, 'corrected', 'new log')
	manager.setCurrentFlow(store.val.value)
	flushSync()
	expect(manager.isManuallyEdited('gate')).toBe(false)
	expect(manager.isManuallyEdited('email')).toBe(true)
	manager.acceptModule('gate', store)
	flushSync()
	expect(Object.keys(manager.moduleActions)).toEqual(['email', 'log'])
	expect(manager.rejectAll(store)).toBe(true)
	flushSync()
	expect(store.val).toEqual(flow(250, 'corrected', 'old log'))
	expect(Object.keys(manager.moduleActions)).toEqual(['email'])
	manager.undoReview(store)
	flushSync()
	expect(store.val).toEqual(flow(250, 'corrected', 'new log'))
	expect(manager.isManuallyEdited('email')).toBe(true)
	manager.acceptAll(store)
	flushSync()
	expect(manager.hasPendingChanges).toBe(false)
	manager.undoReview(store)
	flushSync()
	expect(Object.keys(manager.moduleActions)).toEqual(['email', 'log'])
})

it('reviews step order and flow settings even when the graph only supplies modules', () => {
	const { manager, store } = reviewFixture()
	manager.acceptAll(store)
	flushSync()
	const finish = manager.beginAiEdit(store)
	store.val.value.modules.reverse()
	store.val.value.timeout = 5
	finish()
	manager.setCurrentFlow({ modules: store.val.value.modules })
	flushSync()
	expect(manager.moduleActions['flow-order']?.pending).toBe(true)
	expect(manager.moduleActions['flow-timeout']?.pending).toBe(true)
	manager.rejectAll(store)
	flushSync()
	expect(store.val.value.modules.map((m) => m.id)).toEqual(['gate', 'log'])
	expect(store.val.value.timeout).toBeUndefined()
	manager.undoReview(store)
	flushSync()
	store.val.value.timeout = 10
	manager.rejectAll(store)
	flushSync()
	expect(store.val.value.timeout).toBe(10)
	expect(Object.keys(manager.moduleActions)).toEqual(['flow-timeout'])
})

it('does not undo a rejection over later edits', () => {
	const { manager, store } = reviewFixture()
	manager.rejectAll(store)
	flushSync()
	expect(manager.canUndoReview).toBe(true)
	store.val.summary = 'Later edit'
	expect(manager.canUndoReview).toBe(false)
	manager.undoReview(store)
	expect(store.val.summary).toBe('Later edit')
})

it('reviews later AI changes against the last correction, including after undo', () => {
	const { manager, store, flow } = reviewFixture()
	store.val = flow(250, 'corrected', 'new log')
	manager.setCurrentFlow(store.val.value)
	flushSync()
	for (const recipient of ['corrected', 'second suggestion', 'original']) {
		const finish = manager.beginAiEdit(store)
		store.val = flow(300, recipient, 'new log')
		finish()
		flushSync()
		expect(manager.isManuallyEdited('email')).toBe(recipient === 'corrected')
		expect(manager.revisedByAi('email')).toBe(recipient !== 'corrected')
		expect(manager.moduleActions.email?.pending).toBe(true)
	}
	manager.rejectAll(store)
	flushSync()
	expect(store.val).toEqual(flow(100, 'corrected', 'old log'))
	manager.undoReview(store)
	flushSync()
	expect(store.val).toEqual(flow(300, 'original', 'new log'))
	manager.rejectModule('email', store)
	flushSync()
	expect(store.val).toEqual(flow(300, 'corrected', 'new log'))
})

it('can reject a later loop reorder without losing a corrected step', () => {
	const loop = (email: string, reverse = false) => {
		const steps = [createRawScriptModule('email', email), createRawScriptModule('log', 'log')]
		return createExtendedOpenFlow({
			modules: [createForloopModule('loop', reverse ? steps.reverse() : steps)]
		})
	}
	const { manager, store } = startReview(loop('original'), loop('proposed'))
	store.val = loop('corrected')
	manager.setCurrentFlow(store.val.value)
	flushSync()
	const finish = manager.beginAiEdit(store)
	store.val = loop('corrected', true)
	finish()
	flushSync()
	expect(manager.rejectAll(store)).toBe(true)
	flushSync()
	expect(store.val).toEqual(loop('corrected'))
	expect(Object.keys(manager.moduleActions)).toEqual(['email'])
	manager.undoReview(store)
	flushSync()
	manager.acceptModule('loop', store)
	flushSync()
	expect(Object.keys(manager.moduleActions)).toEqual(['email'])
	expect(store.val).toEqual(loop('corrected', true))
})

it('retains the new parent needed by a manually corrected child on bulk rejection', () => {
	const { manager, store, flow } = reviewFixture(true)
	store.val = flow(250, 'corrected', 'new log')
	manager.setCurrentFlow(store.val.value)
	flushSync()
	expect(manager.rejectAll(store)).toBe(true)
	flushSync()
	expect(store.val.value.modules).toEqual([flow(250, 'corrected', 'new log').value.modules[0]])
	expect(Object.keys(manager.moduleActions)).toEqual(['gate', 'email'])
})
