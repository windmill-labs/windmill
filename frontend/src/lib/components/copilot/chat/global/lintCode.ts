import type { LintIssue } from '../shared'

/** The languages the chat lints without an editor: those the editor checks with Monaco's own
 * TypeScript worker. The editor checks deno with Deno's language server, whose globals and
 * import rules the worker does not have. */
export const TS_LINT_LANGUAGES = ['bun', 'bunnative', 'nativets'] as const
export type TsLintLanguage = (typeof TS_LINT_LANGUAGES)[number]

export function isTsLintLanguage(language: string | undefined): language is TsLintLanguage {
	return (TS_LINT_LANGUAGES as readonly (string | undefined)[]).includes(language)
}

/** What the worker checks: the code, then the workspace's resource types. `export {}` makes the
 * file a module, so its `RT` namespace is local to it: it shadows the global `RT` an open editor
 * registered for its own workspace, and nothing this lint declares reaches other models. The
 * namespace is ambient, as in the editor's `rt.d.ts`, or its types would not be exported. The
 * code comes first so its diagnostics keep their line numbers. */
export function buildLintSource(code: string, rtNamespace: string): string {
	return `${code}\nexport {}\ndeclare ${rtNamespace}\n`
}

/** Of the packages imported, named as type acquisition names them, those whose exports are
 * `any`, which hides errors in their use: `untyped` has no declarations registered (a misspelled
 * or private package, one that ships no types, a lookup that failed), and `incomplete` had a
 * declaration file fail to download, `failedModules` naming the module of each failure.
 * Specifiers with a scheme (`bun:sqlite`) are runtime modules, typed by the runtime's package. */
export function packageTypeGaps(
	packages: readonly string[],
	libPaths: readonly string[],
	failedModules: ReadonlySet<string>
): { untyped: string[]; incomplete: string[] } {
	// A package's `package.json` is registered whether or not it has types.
	const has = (dir: string) =>
		libPaths.some((p) => p.startsWith(`file:///node_modules/${dir}/`) && /\.d\.[cm]?ts$/.test(p))
	const untyped: string[] = []
	const incomplete: string[] = []
	for (const name of new Set(packages)) {
		if (name.includes(':')) continue
		const unversioned = name.lastIndexOf('@') > 0 ? name.slice(0, name.lastIndexOf('@')) : name
		const dt = `@types/${unversioned.startsWith('@') ? unversioned.slice(1).replace('/', '__') : unversioned}`
		if (!has(name) && !has(dt)) untyped.push(name)
		else if (failedModules.has(unversioned) || failedModules.has(dt)) incomplete.push(name)
	}
	return { untyped, incomplete }
}

/** The parts of a TypeScript `Diagnostic` the worker sends back. */
export type WorkerDiagnostic = {
	start?: number
	category: number
	code: number
	messageText: string | DiagnosticMessageChain
}
type DiagnosticMessageChain = { messageText: string; next?: DiagnosticMessageChain[] }

export type CodeLintResult = {
	errorCount: number
	warningCount: number
	errors: LintIssue[]
	warnings: LintIssue[]
}

const CATEGORY_WARNING = 0
const CATEGORY_ERROR = 1

const CANNOT_FIND_MODULE = new Set([2307, 2792])

/** `skippedImports`: the imports this lint deliberately loads no types for. Whether a worker
 * reports them missing depends on its module resolution, so their errors are dropped. */
export function diagnosticsToLintResult(
	diagnostics: WorkerDiagnostic[],
	code: string,
	ignoredCodes: readonly number[],
	skippedImports: readonly string[] = []
): CodeLintResult {
	const result: CodeLintResult = { errorCount: 0, warningCount: 0, errors: [], warnings: [] }
	for (const d of diagnostics) {
		const start = d.start ?? 0
		// Past the code and its end of file is the resource-type namespace this lint appended.
		if (start > code.length || ignoredCodes.includes(d.code)) continue
		const message = flatten(d.messageText)
		if (CANNOT_FIND_MODULE.has(d.code) && skippedImports.some((i) => message.includes(`'${i}'`))) {
			continue
		}
		const issue = { ...lineAndColumn(code, start), message }
		if (d.category === CATEGORY_ERROR) result.errors.push(issue)
		else if (d.category === CATEGORY_WARNING) result.warnings.push(issue)
	}
	result.errorCount = result.errors.length
	result.warningCount = result.warnings.length
	return result
}

function lineAndColumn(code: string, offset: number) {
	const before = code.slice(0, offset)
	const lineStart = before.lastIndexOf('\n') + 1
	return {
		startLineNumber: before.split('\n').length,
		startColumn: offset - lineStart + 1
	}
}

function flatten(message: string | DiagnosticMessageChain, indent = 0): string {
	if (typeof message === 'string') return message
	const own = '  '.repeat(indent) + message.messageText
	const rest = (message.next ?? []).map((m) => flatten(m, indent + 1))
	return [own, ...rest].join('\n')
}
