import { describe, it, expect } from 'vitest'
import { stripLocksForDiff } from './diff_drawer'

const step = (id: string, lock?: string) =>
	({ id, value: { type: 'rawscript', language: 'python3', content: 'x', lock } }) as any

describe('stripLocksForDiff', () => {
	it('drops the lock of every step, nested and special ones included', () => {
		const flow: any = {
			summary: 's',
			value: {
				modules: [
					step('a', 'a-lock'),
					{
						id: 'loop',
						value: { type: 'forloopflow', modules: [step('b', 'b-lock')] }
					}
				],
				failure_module: step('failure', 'f-lock'),
				preprocessor_module: step('preprocessor', 'p-lock')
			}
		}
		stripLocksForDiff(flow)
		expect(JSON.stringify(flow)).not.toContain('lock')
		expect(flow.value.modules[0].value.content).toBe('x')
	})

	it('drops the locks of a single step, as the per-step diff passes it', () => {
		const loop: any = {
			id: 'loop',
			value: { type: 'forloopflow', modules: [step('b', 'b-lock')] }
		}
		const single = step('a', 'a-lock')
		stripLocksForDiff(loop)
		stripLocksForDiff(single)
		expect(JSON.stringify([loop, single])).not.toContain('lock')
	})

	it('leaves a resource whose value has its own modules array untouched', () => {
		const resource: any = {
			resource_type: 'custom',
			value: { modules: ['plugin-a'], lock: 'kept' }
		}
		stripLocksForDiff(resource)
		expect(resource.value).toEqual({ modules: ['plugin-a'], lock: 'kept' })
	})

	it("drops a script's top-level lock", () => {
		const script: any = { path: 'f/x', content: 'x', lock: 'deps' }
		stripLocksForDiff(script)
		expect(script).toEqual({ path: 'f/x', content: 'x' })
	})
})
