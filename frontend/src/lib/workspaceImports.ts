const TS_WORKSPACE_IMPORT = /(?:\bfrom|\bimport|\brequire)\s*\(?\s*["'`](?:\.{1,2}\/|\/)/
const PY_WORKSPACE_IMPORT = /^\s*(?:from\s+(?:\.|[uf]\.)|import\s+[uf]\.)/m

/** Whether `code` imports other workspace scripts, relatively or by path. Textual, so approximate. */
export function importsWorkspaceScripts(language: string | undefined, code: string | undefined) {
	if (!code) return false
	if (language === 'python3') return PY_WORKSPACE_IMPORT.test(code)
	if (
		language === 'bun' ||
		language === 'bunnative' ||
		language === 'deno' ||
		language === 'nativets'
	)
		return TS_WORKSPACE_IMPORT.test(code)
	return false
}

/** Whether a flow's steps use workspace scripts, by path or through an inline step's imports. */
export function flowUsesWorkspaceScripts(value: unknown): boolean {
	if (Array.isArray(value)) return value.some(flowUsesWorkspaceScripts)
	if (!value || typeof value !== 'object') return false
	const v = value as Record<string, unknown>
	if (v.type === 'script' && typeof v.path === 'string' && !v.path.startsWith('hub/')) return true
	if (v.type === 'rawscript' && importsWorkspaceScripts(v.language as string, v.content as string))
		return true
	return Object.values(v).some(flowUsesWorkspaceScripts)
}
