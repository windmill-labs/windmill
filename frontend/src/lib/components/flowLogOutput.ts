// Remove only a known worker preamble. Never search past a warning or into user output.
export function stepLogOutput(logs: string): string {
	const header = /^job=[\da-f-]+ tag=\S+ worker=\S+ hostname=\S+(?: isolation=\S+)?(?:[\r\n]+|$)/
	if (!header.test(logs)) return logs

	return logs
		.replace(header, '')
		.replace(/^--- BUN INSTALL ---[\r\n]+empty dependencies, skipping install[\r\n]+/, '')
		.replace(/^loaded from local cache: [^\r\n]+[\r\n]+/, '')
		.replace(/^--- [\w# .()-]+ EXECUTION ---[\r\n]+/, '')
		.replace(
			/^wrote cached binary: [^\r\n]+ \(backed by EE distributed object store: (?:true|false)\)[\r\n]+/,
			''
		)
}

export function flowLogOutput(logs: string): string {
	return /^Flow job (?:completed with (?:success|error)|canceled)[\r\n]*$/.test(logs) ? '' : logs
}
