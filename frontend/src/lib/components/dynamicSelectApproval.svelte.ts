import { untrack } from 'svelte'
import { JobService, type GetDynamicSelectApprovalResponse, type RunnableKind } from '$lib/gen'

// One approval covers every dynamic select input of a runnable, so the inputs of one runnable on a
// page share it: one read per approval epoch, one prompt (the form's banner, or else the first input), and
// approving through it moves the epoch, so every input reads its approval again.
let epochs = $state<Record<string, number>>({})
let prompters = $state<Record<string, string[]>>({})
const reads = new Map<string, Promise<GetDynamicSelectApprovalResponse>>()

export function approvalKey(workspace: string, runnableKind: RunnableKind, path: string): string {
	return `${workspace}:${runnableKind}:${path}`
}

export function approvalEpoch(key: string): number {
	return epochs[key] ?? 0
}

export function bumpApprovalEpoch(key: string): void {
	epochs[key] = (epochs[key] ?? 0) + 1
}

export function readApproval(
	key: string,
	epoch: number,
	workspace: string,
	runnableKind: RunnableKind,
	path: string
): Promise<GetDynamicSelectApprovalResponse> {
	const id = `${key}@${epoch}`
	let read = reads.get(id)
	if (!read) {
		read = JobService.getDynamicSelectApproval({ workspace, path, runnableKind })
		read.catch(() => reads.delete(id))
		reads.set(id, read)
	}
	return read
}

/** Registers a place that may show the prompt, `first` for a form's banner; returns its
 * unregistration. */
export function registerPrompter(key: string, input: string, first = false): () => void {
	// Called from an effect, which must not depend on the list it writes.
	untrack(() => {
		const others = prompters[key] ?? []
		prompters[key] = first ? [input, ...others] : [...others, input]
	})
	return () => untrack(() => (prompters[key] = (prompters[key] ?? []).filter((x) => x !== input)))
}

export function isPrompter(key: string, input: string): boolean {
	return prompters[key]?.[0] === input
}
