import { get } from 'svelte/store'
import { expect, it } from 'vitest'
import { initHistory } from '$lib/history.svelte'
import type { ExtendedOpenFlow } from '../types'
import { addFlowInput } from './newFlowInput'

it('adds the step input as a flow input in one undo step, without what reads the step form', () => {
	const flow = {
		summary: '',
		value: { modules: [] },
		schema: { type: 'object', properties: { note: { type: 'string' } }, required: [] }
	} as ExtendedOpenFlow
	const editor = {
		flowStore: { val: flow },
		previewArgs: { val: { note: 'x' } as Record<string, any> },
		history: initHistory(flow)
	}
	const showExpr = "fields.mode === 'a'"
	addFlowInput(editor, 'amount', { type: 'number', default: 5, showExpr }, true)
	expect(editor.flowStore.val.schema).toEqual({
		type: 'object',
		order: ['note', 'amount'],
		properties: { note: { type: 'string' }, amount: { type: 'number', default: 5 } },
		required: ['amount']
	})
	expect(editor.previewArgs.val).toEqual({ note: 'x', amount: 5 })
	expect(get(editor.history).history).toHaveLength(2)

	addFlowInput(editor, 'amount', { type: 'string' }, false)
	expect(editor.flowStore.val.schema?.properties).toHaveProperty('amount.type', 'number')
})
