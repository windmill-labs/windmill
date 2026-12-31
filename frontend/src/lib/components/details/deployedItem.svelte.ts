import { ApiError, FlowService, ScriptService } from '$lib/gen'
import { sendUserToast } from '$lib/toast'
import { resource } from 'runed'
import { toggleWorkspaceErrorHandler } from './errorHandlerToggle'

/** The deployed script or flow at `path`, read from its row: an editor's loaded item is the
 *  deployed one with its draft laid over it, so its mute flag and run-as user are the draft's,
 *  which can differ from what is deployed. `path` is undefined while nothing is deployed, and
 *  `current` retains the last successful lookup for that workspace and path during a
 *  transient failure. */
export function useDeployedItem(
	kind: 'script' | 'flow',
	workspaceGetter: () => string | undefined,
	pathGetter: () => string | undefined,
	versionGetter?: () => number | string | undefined
) {
	const item = resource(
		() => ({ workspace: workspaceGetter(), path: pathGetter(), version: versionGetter?.() }),
		async ({ workspace, path }, previous, { signal }) => {
			if (!workspace || !path) return undefined
			const read = () =>
				kind === 'flow'
					? FlowService.getFlowByPath({ workspace, path })
					: ScriptService.getScriptByPath({ workspace, path })
			const firstLookup = workspace !== previous?.workspace || path !== previous?.path
			for (let attempt = 0; ; attempt++) {
				try {
					const deployed = await read()
					signal.throwIfAborted()
					return { workspace, path, deployed }
				} catch (error) {
					signal.throwIfAborted()
					if (error instanceof ApiError && [401, 403, 404].includes(error.status)) {
						return undefined
					}
					if (!firstLookup || attempt > 0) throw error
				}
			}
		}
	)

	function current() {
		const result = item.current
		return result && result.workspace === workspaceGetter() && result.path === pathGetter()
			? result.deployed
			: undefined
	}

	return {
		get current() {
			return current()
		},
		get lookupFailed() {
			return !!item.error
		},
		get muted() {
			return !!current()?.ws_error_handler_muted
		},
		/** Reads the row again, for a deploy to compare against what is deployed right now. */
		async refetch() {
			const result = pathGetter() ? await item.refetch() : undefined
			return result && result.workspace === workspaceGetter() && result.path === pathGetter()
				? result.deployed
				: undefined
		},
		async toggle() {
			const path = pathGetter()
			if (!path) return
			// A click asks for the opposite of what the switch shows. Without the row the switch
			// shows "off" whatever is deployed, and would never show a muted item as muted: read
			// the row first, and leave a flag already at the asked value as it is.
			const workspace = workspaceGetter()
			const muted = !current()?.ws_error_handler_muted
			const deployed = (!item.error ? current() : undefined) ?? (await item.refetch())?.deployed
			if (!deployed) {
				sendUserToast(`Could not read the deployed ${kind}, try again`, true)
				return
			}
			if (!!deployed.ws_error_handler_muted === muted) return
			const next = await toggleWorkspaceErrorHandler(workspace, kind, path, !muted)
			const result = item.current
			if (next !== undefined && result?.workspace === workspace && result?.path === path) {
				item.mutate({ ...result, deployed: { ...result.deployed, ws_error_handler_muted: next } })
			}
		}
	}
}
