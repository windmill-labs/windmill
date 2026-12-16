// Approving a runnable's dynamic select functions approves every input of it on the page: each one
// reads its approval again when the key's epoch moves.
let epochs = $state<Record<string, number>>({})

export function approvalEpoch(key: string): number {
	return epochs[key] ?? 0
}

export function bumpApprovalEpoch(key: string): void {
	epochs[key] = (epochs[key] ?? 0) + 1
}
