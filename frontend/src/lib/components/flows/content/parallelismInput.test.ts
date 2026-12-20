import { expect, it } from 'vitest'
import { parallelismInput } from './parallelismInput'

it('preserves a numeric limit until the editor changes it in place', () => {
	const step = { parallelism: 4 }
	const input = parallelismInput(step)
	if (input?.type !== 'static') throw new Error('Expected a static limit')

	input.value = 4
	expect(step.parallelism).toBe(4)
	input.value = 7
	expect(step.parallelism).toEqual({ type: 'static', value: 7 })
})
