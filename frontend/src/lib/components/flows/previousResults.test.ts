import { describe, expect, it } from 'vitest'
import type { FlowModule, OpenFlow } from '$lib/gen'
import {
	dfsByModule,
	getPreviousIds,
	getPreviousModule,
	getStepPropPicker,
	resultReferences
} from './previousResults'

function makeRawModule(id: string): FlowModule {
	return {
		id,
		summary: id,
		value: {
			type: 'rawscript',
			content: '',
			language: 'python3',
			input_transforms: {}
		} as any
	} as FlowModule
}

function makeFlowModuleTool(module: FlowModule): FlowModule {
	return {
		id: module.id,
		summary: module.summary,
		value: {
			tool_type: 'flowmodule',
			...module.value
		} as any
	} as FlowModule
}

function makeAiAgent(id: string, tools: FlowModule[]): FlowModule {
	return {
		id,
		summary: id,
		value: {
			type: 'aiagent',
			tools,
			input_transforms: {}
		} as any
	} as FlowModule
}

describe('previousResults', () => {
	it('requests only referenced results unless the step key is computed', () => {
		const all = () => ['first', 'second']
		const expr = `flow_input.results ?? results?.first ?? results['step-2'] ?? "results.other"`
		expect([...resultReferences(expr, all)]).toEqual(['first', 'step-2'])
		expect([...resultReferences('results[flow_input.key]', all)]).toEqual(['first', 'second'])
	})

	it('uses the edited flow inputs and pin alongside the selected nested iteration', () => {
		const a = makeRawModule('a')
		const b = makeRawModule('b')
		const loop = (id: string, modules: FlowModule[]): FlowModule => ({
			id,
			value: {
				type: 'forloopflow',
				iterator: { type: 'javascript', expr: '[1, 2]' },
				skip_failures: false,
				modules
			}
		})
		const inner = loop('inner', [a, b])
		const flow: OpenFlow = {
			summary: 'Flow',
			schema: { properties: { client: {}, iter: {}, iter_parent: {} } },
			value: { modules: [loop('outer', [inner])] }
		}
		const iter = { index: 0, value: 'inner' }
		const iter_parent = { index: 1, value: 'outer' }
		const state = {
			inner: { previewArgs: { iter, iter_parent, client: 'old', iter_parent_parent: 'old' } },
			a: { previewResult: 'recorded' }
		}
		const args = { client: 'edited', iter: 'first', iter_parent: 'second' }
		const inputs = () =>
			getStepPropPicker(state, inner, a, b.id, flow, args, false).pickableProperties
		a.mock = { enabled: true, return_value: false }
		expect(inputs().loopDepth).toBe(2)
		expect(inputs().flow_input).toEqual({
			client: 'edited',
			iter,
			iter_parent,
			iter_parent_parent: 'first',
			iter_parent_parent_parent: 'second'
		})
		expect(inputs().priorIds.a).toBe(false)
		a.mock.return_value = null
		expect(inputs().priorIds.a).toBeNull()
		a.mock.enabled = false
		expect(inputs().priorIds.a).toBe('recorded')
	})

	it('returns real ai agent tools when walking parent chains', () => {
		const setup = makeRawModule('setup')
		const lookup = makeFlowModuleTool(makeRawModule('lookup_user'))
		const sum = makeFlowModuleTool(makeRawModule('sum'))
		const agent = makeAiAgent('agent', [lookup, sum])

		const path = dfsByModule('sum', [setup, agent])

		expect(path).toEqual([sum, agent])
		expect(path[0]).toBe(sum)
	})

	it('keeps previous-id ordering for ai agent flowmodule tools', () => {
		const setup = makeRawModule('setup')
		const lookup = makeFlowModuleTool(makeRawModule('lookup_user'))
		const sum = makeFlowModuleTool(makeRawModule('sum'))
		const agent = makeAiAgent('agent', [lookup, sum])
		const flow: OpenFlow = {
			summary: 'Flow',
			value: {
				modules: [setup, agent]
			}
		}

		expect(dfsByModule('sum', flow.value.modules, false).map((module) => module.id)).toEqual([
			'sum',
			'lookup_user',
			'setup'
		])
		expect(getPreviousIds('sum', flow, false)).toEqual(['lookup_user', 'setup'])
		expect(getPreviousModule('sum', flow)?.id).toBe('lookup_user')
	})
})
