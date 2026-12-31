// No index covers an audit entry's token, so a token filter reads every entry of the workspace in
// its time range. Measured on a busy cloud workspace: about 0.7s over two days, over 20s past a
// week. Anything that opens the audit logs on a token keeps it to this window around a moment.
const TOKEN_WINDOW_MS = 24 * 60 * 60 * 1000

export function tokenWindow(at: string | number | Date): { after: string; before: string } {
	const t = new Date(at).getTime()
	return {
		after: new Date(t - TOKEN_WINDOW_MS).toISOString(),
		before: new Date(t + TOKEN_WINDOW_MS).toISOString()
	}
}
