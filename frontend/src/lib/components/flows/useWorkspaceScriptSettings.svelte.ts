import { ScriptService } from '$lib/gen'
import type { ScriptAdvancedSettingsFields } from '$lib/components/scriptSettings'

// Loads the advanced runtime settings (concurrency, cache, timeout, ...) of the
// workspace script referenced by a flow step, so the flow editor can surface the
// current values instead of only a "set it on the script" warning. Reactive to
// the path/hash/workspace getters; call reload() after saving new settings.
export function useWorkspaceScriptSettings(
	pathGetter: () => string | undefined,
	hashGetter: () => string | undefined,
	workspaceGetter: () => string | undefined,
	/** Whether the user has a draft of the script: deploying or discarding one that was never
	 *  deployed changes the answer. */
	draftGetter?: () => boolean
) {
	let settings = $state<ScriptAdvancedSettingsFields | undefined>(undefined)
	let loading = $state(false)
	let error = $state<string | undefined>(undefined)
	let draftOnly = $state(false)
	// Guards against an older in-flight load resolving after a newer one and
	// clobbering the displayed settings when path/hash change quickly.
	let loadSeq = 0

	async function load(
		path: string | undefined,
		hash: string | undefined,
		workspace: string | undefined
	) {
		const seq = ++loadSeq
		if (!path || !workspace || path.startsWith('hub/')) {
			settings = undefined
			error = undefined
			draftOnly = false
			// Clear here too: this supersedes any in-flight load, whose guarded
			// finally can no longer reset loading, else the card spins forever.
			loading = false
			return
		}
		loading = true
		error = undefined
		try {
			const script = hash
				? await ScriptService.getScriptByHash({ workspace, hash })
				: // The deployed settings, or the user's draft's when nothing is deployed.
					await ScriptService.getScriptByPath({ workspace, path, getDraft: true })
			if (seq !== loadSeq) return
			draftOnly = 'no_deployed' in script && script.no_deployed === true
			settings = script as ScriptAdvancedSettingsFields
		} catch (e) {
			console.error('Could not load referenced script settings', e)
			if (seq === loadSeq) {
				settings = undefined
				// Surface failure so cards distinguish "load failed" from "not set".
				error = `${(e as { body?: string })?.body ?? e}`
			}
		} finally {
			if (seq === loadSeq) loading = false
		}
	}

	$effect(() => {
		draftGetter?.()
		load(pathGetter(), hashGetter(), workspaceGetter())
	})

	return {
		get settings() {
			return settings
		},
		get loading() {
			return loading
		},
		get error() {
			return error
		},
		/** Nothing is deployed at the path: the settings are the user's draft's. */
		get draftOnly() {
			return draftOnly
		},
		reload() {
			return load(pathGetter(), hashGetter(), workspaceGetter())
		}
	}
}
