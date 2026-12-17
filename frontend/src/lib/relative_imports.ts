import { parse_ts_imports } from 'windmill-parser-wasm-ts'

export function parseTypescriptDeps(code: string): string[] {
	let r = JSON.parse(parse_ts_imports(code))
	if (r.error) {
		console.error(r.error)
		return []
	} else {
		return r.imports
	}
}

export function isTypescriptRelativePath(d: string) {
	return d.startsWith('./') || d.startsWith('../') || d.startsWith('/') || d.startsWith('.../')
}

export function approximateFindPythonRelativePath(code: string) {
	// Relative imports, and imports of workspace scripts by path (`from f.folder.script import x`,
	// `import f.folder.script`)
	const regex = /^\s*(?:from\s+(\.+|[uf]\.)[\w.]*\s+import\s+.+|import\s+[uf]\.[\w.]+.*)$/gm

	// Use match to find all matches in the code
	const matches = code.match(regex)
	return [...(matches?.entries() ?? [])]
}
