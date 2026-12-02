type EmbedderMessageContext = {
	self: Window
	parent: Window | null
	ownOrigin: string
	// The page was opened with a `wm_token`, so its API calls carry that token rather than the
	// session cookie.
	hasUrlToken: boolean
}

// The dev pages are driven by whatever embeds them (the VS Code extension's webview). Only that
// embedder may drive them, and a cross-origin one only when it handed the page a token: without
// one, the page acts with the session cookie, which another site must never steer.
export function isFromEmbedder(
	event: Pick<MessageEvent, 'source' | 'origin'>,
	ctx: EmbedderMessageContext
): boolean {
	if (!ctx.parent || ctx.parent === ctx.self) return false
	if (event.source !== ctx.parent) return false
	return event.origin === ctx.ownOrigin || ctx.hasUrlToken
}

const warnedOrigins = new Set<string>()

export function isFromWindowEmbedder(event: MessageEvent): boolean {
	const ctx = {
		self: window,
		parent: window.parent,
		ownOrigin: window.location.origin,
		hasUrlToken: !!new URLSearchParams(window.location.search).get('wm_token')
	}
	const accepted = isFromEmbedder(event, ctx)
	if (
		!accepted &&
		ctx.parent !== ctx.self &&
		event.source === ctx.parent &&
		!warnedOrigins.has(event.origin)
	) {
		warnedOrigins.add(event.origin)
		console.warn(
			`Ignoring messages from ${event.origin}: the embedding page must be on ${ctx.ownOrigin}, or open this page with a wm_token.`
		)
	}
	return accepted
}
