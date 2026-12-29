// Path parameters are filled into the API route template by the generated client
// (`scripts/openapi-ts-request.ts`). Each value must stay inside its own slot: the browser resolves
// `.`/`..` segments (also as `%2e`) and starts the query at `?` or the fragment at `#`, so an
// unchecked value would address a different route than the one the caller asked for.

/** Parameters whose values are single identifiers and never legitimately contain `/`. */
const SINGLE_SEGMENT_PARAMS = new Set([
	'workspace',
	'workspace_id',
	'target_workspace_id',
	'fork_workspace_id',
	'client_name',
	'client'
])

/** A `remoteDeployWorkspace` value: a workspace followed by the proxy prefix, whose slashes must
 * stay literal for the backend to match the proxy route. The backend checks the key, so a value
 * crafted to look like this one reaches nothing. */
const REMOTE_DEPLOY_WORKSPACE = /^([^/]+)(\/remote_deploy\/proxy\/[A-Za-z0-9]+)$/

export class InvalidPathParamError extends Error {
	constructor(name: string) {
		super(`Invalid value for path parameter "${name}"`)
		this.name = 'InvalidPathParamError'
	}
}

function isDotSegment(segment: string): boolean {
	return /^(\.|%2e){1,2}$/i.test(segment)
}

/** Whether the path part of an already-built URL has a `.`/`..` segment the browser would resolve. */
export function hasDotSegment(url: string): boolean {
	return url.split(/[?#]/)[0].split('/').some(isDotSegment)
}

function encodeSegment(segment: string): string {
	return encodeURI(segment).replace(/[?#]/g, (c) => encodeURIComponent(c))
}

/**
 * Builds an API path from a template, encoding every value placed in the path:
 * ``apiPath`/api/w/${workspace}/jobs_u/get/${id}?${query}` ``. The value right after `/w/` is
 * a workspace (one segment); any other value before the first literal `?` is a path whose `.`/`..`
 * segments, `?` and `#` are refused. Values after that `?` are the caller's already-encoded query.
 */
export function apiPath(strings: TemplateStringsArray, ...values: unknown[]): string {
	let out = strings[0]
	let inQuery = strings[0].includes('?')
	for (let i = 0; i < values.length; i++) {
		const value = String(values[i] ?? '')
		if (inQuery) out += value
		else if (/\/w\/$/.test(out)) out += encodePathParam('workspace', value)
		else if (/[?#]/.test(value)) throw new InvalidPathParamError('path')
		else out += encodePathParam('path', value)
		out += strings[i + 1]
		inQuery ||= strings[i + 1].includes('?')
	}
	return out
}

/** Encodes one path parameter value. Slashes are kept for path-like values (`u/user/script`),
 * but every segment is encoded and `.`/`..` segments are refused. */
export function encodePathParam(name: string, value: string): string {
	if (SINGLE_SEGMENT_PARAMS.has(name)) {
		const remote = name === 'workspace' ? value.match(REMOTE_DEPLOY_WORKSPACE) : null
		if (remote) return encodePathParam(name, remote[1]) + remote[2]
		if (isDotSegment(value)) throw new InvalidPathParamError(name)
		return encodeURIComponent(value)
	}
	const segments = value.split('/')
	if (segments.some(isDotSegment)) throw new InvalidPathParamError(name)
	return segments.map(encodeSegment).join('/')
}
