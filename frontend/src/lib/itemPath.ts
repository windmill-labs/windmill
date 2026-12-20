/**
 * Whether `value` can be the path of an item (script, flow, app, resource...), a hash or a job id,
 * as taken from a route. Item paths are `/`-separated names; none has an empty, `.` or `..`
 * segment, or a character a URL parser would turn into a path boundary: `?`, `#`, `\`, `%` (read
 * again as `%2e`) or a control character (tabs and newlines are dropped, so `.\n.` becomes `..`).
 * Anything else, spaces and non-ASCII letters included, is accepted: apps and triggers have no
 * path constraint in the database, so older rows may hold such names.
 */
export function isItemPath(value: string): boolean {
	if (value === '') return true
	if (/[?#%\\\p{Cc}]/u.test(value)) return false
	return value.split('/').every((segment) => segment !== '' && segment !== '.' && segment !== '..')
}

/** What `/{scripts,flows,apps,apps_raw}/add` mints (`mintDraftPath`): a fresh draft nobody has
 * saved yet, the only path an editor seeds from its link instead of loading it. */
export function isMintedDraftPath(path: string): boolean {
	return /^u\/[^/]+\/draft_[0-9a-f]{8}(_[0-9a-f]{4}){3}_[0-9a-f]{12}$/.test(path)
}

export function nameFromSummary(summary: string): string {
	return summary
		.toLowerCase()
		.replace(/[^a-z0-9_]/g, '_')
		.replace(/_+/g, '_')
		.replace(/^_|_$/g, '')
}

/** A workspace item's path: `u/`, `f/` or `g/`, then at least two names that `isItemPath` accepts.
 * Wider than the backend's `proper_id` on purpose, so app paths stored without that check still
 * open. */
export function isWorkspaceItemPath(path: string): boolean {
	return /^[ufg]\/[^/]+\/[^/]/.test(path) && isItemPath(path)
}

export function isJobId(id: string): boolean {
	return /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i.test(id)
}

/** A frontend route naming an item, each segment of its path encoded: `itemRoute('/flows/get', p)`. */
export function itemRoute(prefix: string, path: string): string {
	return `${prefix}/${path.split('/').map(encodeURIComponent).join('/')}`
}

/** The run page of a job, or undefined for an id that is not one. */
export function runPageHref(jobId: string, workspace: string | undefined): string | undefined {
	if (!isJobId(jobId)) return undefined
	return `/run/${jobId}${workspace ? `?workspace=${encodeURIComponent(workspace)}` : ''}`
}

/** The local dev server port a `?port=` link names, or the default when it names none. */
export function devServerPort(value: string | null | undefined, fallback: string): string {
	return value && /^\d{1,5}$/.test(value) ? value : fallback
}
