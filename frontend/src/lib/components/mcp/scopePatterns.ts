function matchesPattern(name: string, pattern: string): boolean {
	if (pattern === name) return true
	if (!pattern.endsWith('/*')) return false
	const prefix = pattern.slice(0, -2)
	if (!name.startsWith(prefix)) return false
	return name.length === prefix.length || name[prefix.length] === '/'
}

/** Mirrors `is_resource_allowed` in backend/windmill-mcp/src/common/scope.rs: whether a path is
 *  granted by any of these patterns, where a pattern is `*`, an exact path, or `<prefix>/*`. */
export function matchesAnyPattern(path: string, patterns: string[]): boolean {
	if (patterns.length === 0) return false
	if (patterns.includes('*')) return true
	return patterns.some((pattern) => matchesPattern(path, pattern))
}
