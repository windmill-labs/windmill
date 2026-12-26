import { typescriptDefaults } from '@codingame/monaco-vscode-standalone-typescript-language-features'
import { setupTypeAcquisition } from '$lib/ata/index'
import { mapModuleNameToModule } from '$lib/ata/edgeCases'
import { ResourceService } from '$lib/gen'
import { initWasmTs } from '$lib/infer'
import { isTypescriptRelativePath, parseTypescriptDeps } from '$lib/relative_imports'
import { setMonacoTypescriptOptions } from '$lib/components/monacoLanguagesOptions'
import { formatResourceTypes } from '../script/core'
import {
	diagnosticsToLintResult,
	packageTypeGaps,
	type CodeLintResult,
	type TsLintLanguage,
	type WorkerDiagnostic
} from './lintCode'

export type HeadlessLintOutcome =
	| {
			status: 'done'
			result: CodeLintResult
			/** Workspace script imports whose types are not loaded. */
			uncheckedImports: string[]
			/** See `packageTypeGaps`. */
			untypedPackages: string[]
			incompletePackages: string[]
	  }
	/** No diagnostics were obtained, so the code is not known to be clean. */
	| { status: 'incomplete'; reason: string }

const TYPES_DEADLINE_MS = 20_000
const WORKER_DEADLINE_MS = 20_000

export async function lintTypescriptCode(
	workspace: string,
	code: string,
	language: TsLintLanguage
): Promise<HeadlessLintOutcome> {
	setMonacoTypescriptOptions()

	let rtNamespace: string
	try {
		const resourceTypes = await ResourceService.listResourceType({ workspace })
		if (!Array.isArray(resourceTypes)) throw new Error('invalid resource type list')
		rtNamespace = formatResourceTypes(resourceTypes, language === 'bunnative' ? 'bun' : language)
	} catch (e) {
		return { status: 'incomplete', reason: `could not load the workspace's resource types (${e})` }
	}

	try {
		await initWasmTs()
	} catch (e) {
		return { status: 'incomplete', reason: `could not load the TypeScript parser (${e})` }
	}
	const libs: Record<string, string> = {}
	const imports = parseTypescriptDeps(code)
	const controller = new AbortController()
	const acquired = await withDeadline(
		acquireTypes(code, language, libs, controller.signal),
		TYPES_DEADLINE_MS
	)
	if (!acquired) {
		controller.abort()
		return { status: 'incomplete', reason: "the imported packages' types did not load in time" }
	}
	if (acquired.overBudget) {
		return {
			status: 'incomplete',
			reason: "the imported packages' types exceed the 5 MB download budget"
		}
	}
	const gaps = packageTypeGaps(
		[
			...(language === 'bun' ? ['bun-types'] : []),
			...imports.filter((i) => !isTypescriptRelativePath(i)).map(mapModuleNameToModule)
		],
		Object.keys(libs),
		acquired.failedModules
	)
	// Without the runtime's declarations its globals read as errors, which the model would "fix".
	if ([...gaps.untyped, ...gaps.incomplete].includes('bun-types')) {
		return {
			status: 'incomplete',
			reason: "Bun's type declarations (bun-types) did not download; lint again to retry"
		}
	}

	let diagnostics: WorkerDiagnostic[] | undefined
	try {
		diagnostics = await workerDiagnostics(code, rtNamespace, libs)
	} catch (e) {
		return { status: 'incomplete', reason: `the TypeScript worker failed (${e})` }
	}
	if (!diagnostics) {
		return { status: 'incomplete', reason: 'the TypeScript worker did not answer in time' }
	}
	const ignored = typescriptDefaults.getDiagnosticsOptions().diagnosticCodesToIgnore ?? []
	const uncheckedImports = imports.filter(isTypescriptRelativePath)
	return {
		status: 'done',
		result: diagnosticsToLintResult(diagnostics, code, ignored, uncheckedImports),
		uncheckedImports,
		untypedPackages: gaps.untyped,
		incompletePackages: gaps.incomplete
	}
}

/** npm packages' types. Workspace script imports are left out: see `uncheckedImports`.
 * An instance per lint: one remembers each file it fetched or failed on and the budget it spent,
 * and reports neither, so a later lint could not tell what a shared one never loaded. */
async function acquireTypes(
	code: string,
	language: TsLintLanguage,
	libs: Record<string, string>,
	signal: AbortSignal
): Promise<{ failedModules: Set<string>; overBudget: boolean }> {
	const failedModules = new Set<string>()
	let overBudget = false
	if (language === 'nativets') return { failedModules, overBudget }
	const ata = setupTypeAcquisition({
		projectName: 'Windmill',
		signal,
		root: '',
		depsParser: (c) => parseTypescriptDeps(c).filter((d) => !isTypescriptRelativePath(d)),
		logger: {
			log: () => {},
			groupCollapsed: () => {},
			groupEnd: () => {},
			error: (message: string) => {
				if (message.startsWith('Exceeded the types download budget')) overBudget = true
				// A failed file is reported as "... for <module>".
				else failedModules.add(/ for (\S+)$/.exec(message)?.[1] ?? message)
			}
		},
		delegate: {
			receivedFile: (content, path) => {
				libs[path] = content
			},
			localFile: () => {}
		}
	})
	if (language === 'bun') await ata('import "bun-types"')
	await ata(code)
	return { failedModules, overBudget }
}

// Monaco's normal worker shares globals across all models. A separate worker also
// lets us stop a timed-out check even if TypeScript never returns.
async function workerDiagnostics(code: string, rtNamespace: string, libs: Record<string, string>) {
	const worker = new Worker(new URL('./lint.worker.js', import.meta.url), { type: 'module' })
	try {
		const result = new Promise<WorkerDiagnostic[]>((resolve, reject) => {
			worker.onmessage = ({ data }) => resolve(data)
			worker.onerror = (e) => reject(new Error(e.message))
			worker.postMessage({
				code,
				rtNamespace,
				libs,
				compilerOptions: typescriptDefaults.getCompilerOptions()
			})
		})
		return await withDeadline(result, WORKER_DEADLINE_MS)
	} finally {
		worker.terminate()
	}
}

async function withDeadline<T>(promise: Promise<T>, ms: number): Promise<T | undefined> {
	let timer: ReturnType<typeof setTimeout> | undefined
	const timeout = new Promise<undefined>((resolve) => {
		timer = setTimeout(() => resolve(undefined), ms)
	})
	try {
		return await Promise.race([promise, timeout])
	} finally {
		clearTimeout(timer)
	}
}
