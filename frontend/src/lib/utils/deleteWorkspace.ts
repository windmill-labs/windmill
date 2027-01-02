import { WorkspaceService } from '$lib/gen'

/** Whether the server answered a workspace deletion before finishing it, as it does for one that
 * outlasts the request. */
export function isDeletionPending(answer: string): boolean {
	return answer.includes('continues in the background')
}

const POLL_MS = 3000
const MAX_WAIT_MS = 10 * 60 * 1000

/** Delete a workspace and return once it is gone, for callers whose next step needs that: deleting
 * its parent, reusing its id. Returns the server's answer. */
export async function deleteWorkspaceAndWait(workspace: string): Promise<string> {
	const answer = await WorkspaceService.deleteWorkspace({ workspace })
	if (!isDeletionPending(answer)) return answer
	const deadline = Date.now() + MAX_WAIT_MS
	while (Date.now() < deadline) {
		await new Promise((resolve) => setTimeout(resolve, POLL_MS))
		if (!(await WorkspaceService.existsWorkspace({ requestBody: { id: workspace } }))) return answer
	}
	throw new Error(`${workspace} is still being deleted, or its deletion failed. Try again later.`)
}
