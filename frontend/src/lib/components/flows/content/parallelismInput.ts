import type { InputTransform } from '$lib/gen'

// Older flows store a bare number. InputTransformForm edits properties in place,
// so only materialize the transform in the draft when the user changes one.
export function parallelismInput(step: {
	parallelism?: number | InputTransform
}): InputTransform | undefined {
	const limit = step.parallelism
	if (typeof limit !== 'number') return limit

	return new Proxy(
		{ type: 'static' as const, value: limit },
		{
			set(arg, key, value) {
				if (Reflect.get(arg, key) === value) return true
				Reflect.set(arg, key, value)
				step.parallelism = { ...arg }
				return true
			}
		}
	)
}
