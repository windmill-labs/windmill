/** The workspace a request failed for because it no longer exists, from the API's 404. */
export function missingWorkspaceId(e: unknown): string | undefined {
	const { status, body } = (e ?? {}) as { status?: unknown; body?: unknown }
	if (status != 404 || typeof body !== 'string') return undefined
	return body.match(/workspace (\S+) not found/)?.[1]
}
