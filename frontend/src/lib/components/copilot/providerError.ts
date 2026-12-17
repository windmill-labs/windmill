export type ProviderErrorSummary = {
	/** Status and message as one line of plain text, e.g. `400: invalid x-api-key`. */
	text: string
	/** The provider refused the credentials, so the fix is in the AI settings. */
	auth: boolean
	/** What to do about it, when the failure has a known cause beyond the message. */
	hint?: string
	/** Facts to quote when reporting the failure, shown collapsed under the message. */
	details: { label: string; value: string }[]
	/** The provider's whole error body, uncut. */
	raw?: string
}

export type ProviderErrorContext = {
	provider?: string
	model?: string
	hint?: string
	at?: Date
}

const MAX_PROVIDER_ERROR_LENGTH = 300

const AUTH_ERROR_TYPES = new Set([
	'authentication_error',
	'permission_error',
	'invalid_api_key',
	'unauthorized'
])

/**
 * Reads a failed AI request the way both provider SDKs report it: `status` is the HTTP
 * status and `error` the parsed body, the whole body for Anthropic
 * (`{type, error: {type, message}, request_id}`) and its inner `error` for OpenAI-compatible
 * APIs (`{message, type, code, param}`). The Windmill proxy answers every provider error
 * with a 400 and drops the provider's headers, so a refused key is told by the body's
 * `type` or `code` alone (a 401 or 403 here is Windmill's own answer), and a request ID
 * exists only when the provider puts it in the body.
 */
export function summarizeProviderError(
	err: unknown,
	context: ProviderErrorContext = {}
): ProviderErrorSummary {
	const e = err as
		| {
				status?: unknown
				error?: unknown
				message?: unknown
				requestID?: unknown
				request_id?: unknown
		  }
		| undefined
	const status = typeof e?.status === 'number' ? e.status : undefined
	const body = e?.error as Record<string, any> | string | undefined
	const inner =
		body && typeof body === 'object' && body.error && typeof body.error === 'object'
			? body.error
			: body
	const type = inner && typeof inner === 'object' ? stringOrUndefined(inner.type) : undefined
	const code = inner && typeof inner === 'object' ? stringOrUndefined(inner.code) : undefined
	let message: string | undefined =
		inner && typeof inner === 'object' && typeof inner.message === 'string'
			? inner.message
			: typeof inner === 'string'
				? inner
				: undefined
	if (!message) {
		const raw =
			err instanceof Error ? err.message : typeof err === 'string' ? err : String(err ?? '')
		// The SDKs prefix their message with the status, which the text already leads with.
		message = status !== undefined ? raw.replace(new RegExp(`^${status}\\s+`), '') : raw
	}
	message = message.trim() || 'The request failed with no message.'
	const fullText = status !== undefined ? `${status}: ${message}` : message
	const text =
		fullText.length > MAX_PROVIDER_ERROR_LENGTH
			? fullText.slice(0, MAX_PROVIDER_ERROR_LENGTH - 1) + '…'
			: fullText
	const auth = [type, code].some((kind) => kind && AUTH_ERROR_TYPES.has(kind.toLowerCase()))

	const requestId =
		stringOrUndefined(e?.requestID) ??
		stringOrUndefined(e?.request_id) ??
		(body && typeof body === 'object' ? stringOrUndefined(body.request_id) : undefined)
	const details = [
		{ label: 'Request ID', value: requestId },
		{ label: 'Error type', value: type },
		{ label: 'Error code', value: code !== type ? code : undefined },
		{ label: 'Provider', value: context.provider },
		{ label: 'Model', value: context.model },
		{ label: 'Time', value: context.at?.toISOString() }
	].filter((d): d is { label: string; value: string } => !!d.value)
	// With no provider body, the uncut message is the only full record of a long error.
	const raw =
		body !== undefined
			? typeof body === 'string'
				? body
				: JSON.stringify(body, null, 2)
			: fullText !== text
				? fullText
				: undefined

	return { text, auth, hint: context.hint, details, raw }
}

function stringOrUndefined(v: unknown): string | undefined {
	return typeof v === 'string' && v !== '' ? v : undefined
}
