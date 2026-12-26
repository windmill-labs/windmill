/** The languages the chat lints without an editor: those the editor checks with Monaco's own
 * TypeScript worker. The editor checks deno with Deno's language server, whose globals and
 * import rules the worker does not have. */
export const TS_LINT_LANGUAGES = ['bun', 'bunnative', 'nativets'] as const
export type TsLintLanguage = (typeof TS_LINT_LANGUAGES)[number]

export function isTsLintLanguage(language: string | undefined): language is TsLintLanguage {
	return (TS_LINT_LANGUAGES as readonly (string | undefined)[]).includes(language)
}

/** Of the packages imported, named as type acquisition names them, those whose exports are
 * `any`, which hides errors in their use: `untyped` got no declarations (a misspelled or private
 * package, one that ships no types, a lookup that failed), and `incomplete` had a file fail to
 * download, even if it was the only one, `failedModules` naming the module of each failure. `downloaded` holds
 * the paths type acquisition gave the files it fetched (`/node_modules/<package>/...`).
 * Specifiers with a scheme (`bun:sqlite`) are runtime modules, typed by the runtime's package. */
export function packageTypeGaps(
	packages: readonly string[],
	downloaded: readonly string[],
	failedModules: ReadonlySet<string>
): { untyped: string[]; incomplete: string[] } {
	// A package's `package.json` is fetched whether or not it has types.
	const has = (dir: string) =>
		downloaded.some((p) => p.startsWith(`/node_modules/${dir}/`) && /\.d\.[cm]?ts$/.test(p))
	const untyped: string[] = []
	const incomplete: string[] = []
	for (const name of new Set(packages)) {
		if (name.includes(':')) continue
		const unversioned = name.lastIndexOf('@') > 0 ? name.slice(0, name.lastIndexOf('@')) : name
		const dt = `@types/${unversioned.startsWith('@') ? unversioned.slice(1).replace('/', '__') : unversioned}`
		if (failedModules.has(unversioned) || failedModules.has(dt)) incomplete.push(name)
		else if (!has(name) && !has(dt)) untyped.push(name)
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

export type LintIssue = { startLineNumber: number; startColumn: number; message: string }

export type CodeLintResult = {
	errorCount: number
	warningCount: number
	errors: LintIssue[]
	warnings: LintIssue[]
}

/** The lint result as the model reads it. */
export function formatLintResult(lintResult: CodeLintResult): string {
	let response = ''
	const hasIssues = lintResult.errorCount > 0 || lintResult.warningCount > 0

	if (hasIssues) {
		if (lintResult.errorCount > 0) {
			response += `❌ **${lintResult.errorCount} error(s)** found that must be fixed:\n`
			for (const error of lintResult.errors) {
				response += `- Line ${error.startLineNumber}: ${error.message}\n`
			}
		}

		if (lintResult.warningCount > 0) {
			response += `\n⚠️ **${lintResult.warningCount} warning(s)** found:\n`
			for (const warning of lintResult.warnings) {
				response += `- Line ${warning.startLineNumber}: ${warning.message}\n`
			}
		}
	} else {
		response = '✅ No lint issues found.'
	}

	return response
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
		if (ignoredCodes.includes(d.code)) continue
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
