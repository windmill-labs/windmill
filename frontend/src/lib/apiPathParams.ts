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

export class InvalidPathParamError extends Error {
	constructor(name: string) {
		super(`Invalid value for path parameter "${name}"`)
		this.name = 'InvalidPathParamError'
	}
}

function isDotSegment(segment: string): boolean {
	return /^(\.|%2e){1,2}$/i.test(segment)
}

function encodeSegment(segment: string): string {
	return encodeURI(segment).replace(/[?#]/g, (c) => encodeURIComponent(c))
}

/** Encodes one path parameter value. Slashes are kept for path-like values (`u/user/script`),
 * but every segment is encoded and `.`/`..` segments are refused. */
export function encodePathParam(name: string, value: string): string {
	if (SINGLE_SEGMENT_PARAMS.has(name)) {
		if (isDotSegment(value)) throw new InvalidPathParamError(name)
		return encodeURIComponent(value)
	}
	const segments = value.split('/')
	if (segments.some(isDotSegment)) throw new InvalidPathParamError(name)
	return segments.map(encodeSegment).join('/')
}
