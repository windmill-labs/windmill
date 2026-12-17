/**
 * Normalizes a `/`-rooted file path and encodes each segment, so the result appended to a URL
 * prefix always names a file below that prefix: `.`/`..` are resolved here rather than by the
 * browser's URL parser, and `?`, `#`, `\` and `%` (so no `%2e%2e`) cannot reach the URL
 * unencoded. Returns `undefined` when the path climbs above its root.
 */
export function confinedSubpath(path: string): string | undefined {
	const out: string[] = []
	const segments = path.split('/')
	// A leading `/` gives an empty first segment, which is the root itself.
	if (segments[0] === '') segments.shift()
	for (const segment of segments) {
		if (segment === '.') continue
		if (segment === '..') {
			if (out.length === 0) return undefined
			out.pop()
			continue
		}
		out.push(encodeURI(segment).replace(/[?#]/g, (c) => encodeURIComponent(c)))
	}
	return '/' + out.join('/')
}

/** URL of a script's relative or absolute local import, below the tokened raw-script `root`. */
export function localImportUrl(
	root: string,
	scriptPath: string,
	specifier: string
): string | undefined {
	const path = specifier.startsWith('/')
		? specifier
		: '/' + scriptPath + (specifier.startsWith('../') ? '/../' : '/.') + specifier
	const confined = confinedSubpath(path)
	return confined === undefined ? undefined : root + confined
}
