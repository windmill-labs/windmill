import { FlowService, ScriptService } from '$lib/gen'

// A retry is not an edit by whoever presses it: the item keeps the identity it runs as (the
// server still decides whether the caller may preserve it) and nobody's draft is consumed.
const AS_DEPLOYED = { preserve_on_behalf_of: true, skip_draft_deletion: true }

/** Deploys a version that failed to lock again, and returns the hash of the new version. */
export async function retryScriptDeploy(workspace: string, hash: string): Promise<string> {
	const script = await ScriptService.getScriptByHash({ workspace, hash })
	return await ScriptService.createScript({
		workspace,
		requestBody: {
			...script,
			...AS_DEPLOYED,
			parent_hash: hash,
			// Without one, the server generates it.
			lock: undefined
		}
	})
}

/** Deploys a flow whose steps failed to lock again. */
export async function retryFlowDeploy(workspace: string, path: string): Promise<void> {
	const flow = await FlowService.getFlowByPath({ workspace, path })
	await FlowService.updateFlow({
		workspace,
		path,
		requestBody: { ...flow, ...AS_DEPLOYED }
	})
}
