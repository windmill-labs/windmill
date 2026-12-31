import { FlowService, ScriptService, type Flow, type FlowModule, type RawScript } from '$lib/gen'
import { forEachFlowModule } from './components/flows/dfs'
import { deployedPermissionedAs } from './components/itemSettings/onBehalfOf'

// A retry is not an edit by whoever presses it: the item keeps the identity it runs as and
// nobody's draft is consumed. The server replaces that identity with the caller's when they may
// not preserve it, so a retry is offered only where `retryKeepsRunAs`.
const AS_DEPLOYED = { preserve_on_behalf_of: true, skip_draft_deletion: true }

/** Whether a deploy by `user` leaves the item running as it does now. */
export function retryKeepsRunAs(
	user: Parameters<typeof deployedPermissionedAs>[0],
	item: { on_behalf_of?: string; on_behalf_of_email?: string }
): boolean {
	const runsAs = item.on_behalf_of ?? item.on_behalf_of_email
	return !runsAs || deployedPermissionedAs(user, runsAs) === runsAs
}

// Their lock is never empty once generated, so an empty one is a missing one. The other
// languages can end up with an empty lock, PHP without packages for one (`capture_dependency_job` in the worker).
const NEVER_LOCKED_EMPTY: RawScript['language'][] = [
	'python3',
	'bun',
	'bunnative',
	'go',
	'rust',
	'csharp',
	'java',
	'ruby',
	'rlang',
	'ansible'
]

function isUnlocked({ lock, language }: RawScript): boolean {
	return lock == null || (!lock.trim() && NEVER_LOCKED_EMPTY.includes(language))
}

/**
 * Whether an inline step has no lock. A deploy locks only those: when a relock failed
 * instead, every step still has its previous lock, and deploying again would clear the error
 * without locking anything.
 */
export function flowHasUnlockedStep(flow: Pick<Flow, 'value'>): boolean {
	const { modules, failure_module, preprocessor_module } = flow.value
	let unlocked = false
	forEachFlowModule(
		[...modules, failure_module, preprocessor_module].filter((m): m is FlowModule => !!m),
		({ value }) => {
			if (value.type === 'rawscript' && isUnlocked(value)) unlocked = true
		}
	)
	return unlocked
}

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

/** Deploys the given version of a flow again, unless a newer one was deployed since. */
export async function retryFlowDeploy(
	workspace: string,
	path: string,
	versionId: number | undefined
): Promise<void> {
	const flow = await FlowService.getFlowByPath({ workspace, path })
	if (flow.version_id !== versionId) {
		throw new Error('a newer version was deployed, reload the page to see it')
	}
	await FlowService.updateFlow({
		workspace,
		path,
		requestBody: { ...flow, ...AS_DEPLOYED }
	})
}
