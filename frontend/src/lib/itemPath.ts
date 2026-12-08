/**
 * Whether `value` can be the path of an item (script, flow, app, resource...), a hash or a job id,
 * as taken from a route. Item paths are `/`-separated names; none has an empty, `.` or `..`
 * segment, or a character that would end the path in a URL (`?`, `#`) or be decoded again (`%`).
 */
export function isItemPath(value: string): boolean {
	if (value === '') return true
	if (/[?#%\\\s]/.test(value)) return false
	return value.split('/').every((segment) => segment !== '' && segment !== '.' && segment !== '..')
}

/** What `/{scripts,flows,apps,apps_raw}/add` mints (`mintDraftPath`): a fresh draft nobody has
 * saved yet, the only path an editor seeds from its link instead of loading it. */
export function isMintedDraftPath(path: string): boolean {
	return /^u\/[^/]+\/draft_[0-9a-f]{8}(_[0-9a-f]{4}){3}_[0-9a-f]{12}$/.test(path)
}

/** The shape the backend gives a workspace item's path (`u/`, `f/` or `g/`, then at least two
 * names of word characters and dashes). `\w` takes non-ASCII letters, as Postgres's does under a
 * UTF-8 locale. */
export function isWorkspaceItemPath(path: string): boolean {
	return /^[ufg](\/[\p{L}\p{M}\p{N}_-]+){2,}$/u.test(path)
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
