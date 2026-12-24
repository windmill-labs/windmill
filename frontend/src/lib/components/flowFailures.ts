import type { FlowStatus } from '$lib/gen'

/** The failures a flow went past or tried to handle, from its status. */
export function flowFailures(status: FlowStatus | undefined) {
	const failures = status?.continued_on_error ?? []
	// An error is recorded as caught when `catch` starts, so it stays listed when `catch` fails.
	const failedCatches = new Set(
		status?.modules?.filter((m) => m.type === 'Failure' && m.caught_job).map((m) => m.id)
	)
	return {
		/** The list is capped, so there may be more. */
		truncated: failures.length >= 100,
		continued: failures.filter((f) => !f.caught),
		caught: failures.filter((f) => f.caught && !failedCatches.has(f.id)),
		catchFailed: failures.filter((f) => f.caught && failedCatches.has(f.id))
	}
}
