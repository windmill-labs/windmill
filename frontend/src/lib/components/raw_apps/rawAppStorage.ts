const RAW_APP_STORAGE_PREFIX = 'wm_apps_localstorage:'

/** The most one app's store may hold, in characters of its JSON. */
export const RAW_APP_STORAGE_MAX_CHARS = 1024 * 1024

/** Where a sandboxed app's (shimmed) localStorage persists, per app. The editor
 * preview has its own store, so testing in it never touches the deployed app's data. */
export function rawAppStorageKey(workspace: string, path: string, preview = false): string {
	return `${RAW_APP_STORAGE_PREFIX}${preview ? 'p:' : ''}${workspace}:${path}`
}

export function readRawAppStorage(storeKey: string): Record<string, string> {
	try {
		return JSON.parse(localStorage.getItem(storeKey) || '{}')
	} catch (_) {
		return {}
	}
}

/**
 * Applies one `wm_ls_op` relayed by a sandboxed app's storage shim to that app's own
 * store. A `set` that would take the store past `RAW_APP_STORAGE_MAX_CHARS` is dropped,
 * as the browser drops a write past its quota; removals always apply. Answers whether
 * the operation was applied.
 */
export function applyRawAppStorageOp(storeKey: string, d: any): boolean {
	if (!storeKey.startsWith(RAW_APP_STORAGE_PREFIX)) return false
	try {
		const s = readRawAppStorage(storeKey)
		if (d?.op === 'set' && typeof d.key === 'string') s[d.key] = String(d.value)
		else if (d?.op === 'remove' && typeof d.key === 'string') delete s[d.key]
		else if (d?.op === 'clear') for (const k in s) delete s[k]
		else return false
		const serialized = JSON.stringify(s)
		if (d.op === 'set' && serialized.length > RAW_APP_STORAGE_MAX_CHARS) {
			console.warn(
				`localStorage.setItem("${String(d.key).slice(0, 100)}") was not stored: this app's storage would hold ` +
					`${serialized.length} characters, over its limit of ${RAW_APP_STORAGE_MAX_CHARS}. ` +
					'Remove keys it no longer needs, or keep large data in a data table or object storage.'
			)
			return false
		}
		localStorage.setItem(storeKey, serialized)
		return true
	} catch (_) {
		return false
	}
}
