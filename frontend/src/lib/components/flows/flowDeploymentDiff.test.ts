import { expect, it } from 'vitest'
import { cleanFlowForComparison, flowDeploymentChanges } from './flowDeploymentDiff'
import {
	createBranchOneModule,
	createFlow,
	createForloopModule,
	createRawScriptModule
} from './flowDiff.testUtils'

function flow(lock?: string, threshold = 1000) {
	const lookup = createRawScriptModule('a', 'export function main() {}')
	if (lock) Object.assign(lookup.value, { lock, assets: [] })
	const rule = createBranchOneModule(
		'b',
		[],
		[{ expr: `results.a.amount > ${threshold}`, modules: [] }]
	)
	return { value: createFlow([lookup, rule]) }
}

it('omits a generated empty lock from the summary without changing the source for YAML', () => {
	const lock = '{\n  "dependencies": {}\n}\n//bun.lock\n<empty>'
	const deployed = flow(lock)
	expect(flowDeploymentChanges(deployed, flow())).toBe('')
	expect(flowDeploymentChanges(deployed, flow(undefined, 1800))).toBe(
		'Step b · amount > 1000 → amount > 1800'
	)
	expect(deployed.value.modules[0].value).toHaveProperty('lock', lock)
})

it('keeps a nonempty manifest even when Bun emitted no lockfile', () => {
	const deployed = flow('{"dependencies":{"example":"1"}}\n//bun.lock\n<empty>')
	expect(flowDeploymentChanges(deployed, flow())).toBe('Step a changed')
})

it.each([null, false])('detects an explicit %s default even with no step changes', (value) => {
	const deployed = { ...flow(), schema: { properties: { amount: {} } } }
	const draft = { ...flow(), schema: { properties: { amount: { default: value } } } }
	expect(flowDeploymentChanges(deployed, draft)).toBe('Flow inputs changed')
})

it('keeps false inputs and overrides while omitting implicit worker defaults on a copy', () => {
	const step = createRawScriptModule('a', '')
	Object.assign(step.value, { input_transforms: { send: { type: 'static', value: false } } })
	step.stop_after_if = { expr: 'result.done', skip_if_stopped: false }
	const expected = {
		value: createFlow([createForloopModule('b', [step])]),
		draft_triggers: [{ enabled: false }]
	}
	const draft = structuredClone(expected)
	Object.assign(draft.value.modules[0].value, { parallel: false })
	expect(cleanFlowForComparison(draft)).toEqual(expected)
	expect(draft.value.modules[0].value).toHaveProperty('parallel', false)
})
