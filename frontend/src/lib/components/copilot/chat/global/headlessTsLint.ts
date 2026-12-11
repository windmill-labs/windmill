import {
	getTypeScriptWorker,
	typescriptDefaults
} from '@codingame/monaco-vscode-standalone-typescript-language-features'
import { editor as meditor, Uri } from 'monaco-editor'
import { setupTypeAcquisition } from '$lib/ata/index'
import { mapModuleNameToModule } from '$lib/ata/edgeCases'
import { ResourceService } from '$lib/gen'
import { initWasmTs } from '$lib/infer'
import { isTypescriptRelativePath, parseTypescriptDeps } from '$lib/relative_imports'
import { randomUUID } from '$lib/utils/uuid'
import { setMonacoTypescriptOptions } from '$lib/components/monacoLanguagesOptions'
import { initializeVscode } from '$lib/components/vscode'
import { formatResourceTypes } from '../script/core'
import {
	buildLintSource,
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
			/** Imports of other workspace scripts, whose types are not loaded: they would have to
			 * be registered where every open editor, of any workspace, sees them. */
			uncheckedImports: string[]
			/** See `packageTypeGaps`. */
			untypedPackages: string[]
			incompletePackages: string[]
	  }
	/** No diagnostics were obtained, so the code is not known to be clean. */
	| { status: 'incomplete'; reason: string }

const TYPES_DEADLINE_MS = 20_000
const WORKER_DEADLINE_MS = 20_000

/** Type-checks code with the TypeScript worker the editor uses, on a model of its own that is
 * disposed afterwards. */
export async function lintTypescriptCode(
	workspace: string,
	code: string,
	language: TsLintLanguage
): Promise<HeadlessLintOutcome> {
	setMonacoTypescriptOptions()
	await initializeVscode('headlessTsLint')

	let rtNamespace: string
	try {
		const resourceTypes = (await ResourceService.listResourceType({ workspace })) ?? []
		rtNamespace = formatResourceTypes(resourceTypes, language === 'bunnative' ? 'bun' : language)
	} catch (e) {
		return { status: 'incomplete', reason: `could not load the workspace's resource types (${e})` }
	}

	await initWasmTs()
	const imports = parseTypescriptDeps(code)
	const acquired = await withDeadline(acquireTypes(code, language), TYPES_DEADLINE_MS)
	if (!acquired) {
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
		Object.keys(typescriptDefaults.getExtraLibs()),
		acquired.failedModules
	)
	// Without the runtime's declarations its globals read as errors, which the model would "fix".
	if ([...gaps.untyped, ...gaps.incomplete].includes('bun-types')) {
		return {
			status: 'incomplete',
			reason: "Bun's type declarations (bun-types) did not download; lint again to retry"
		}
	}

	// Syntax errors come from the code alone: an unterminated block or string would otherwise
	// swallow the appended declarations and be reported past the end of the code. One model at
	// a time, so the code-only one, which may be a global script, shares no program with the other.
	const diagnostics = await withDeadline(
		(async () => [
			...(await diagnosticsOf(code, 'syntactic')),
			...(await diagnosticsOf(buildLintSource(code, rtNamespace), 'semantic'))
		])(),
		WORKER_DEADLINE_MS
	)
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

async function diagnosticsOf(
	source: string,
	kind: 'syntactic' | 'semantic'
): Promise<WorkerDiagnostic[]> {
	const uri = Uri.parse(`file:///__wmlint__/${randomUUID()}/main.ts`)
	const model = meditor.createModel(source, 'typescript', uri)
	try {
		return await workerDiagnostics(uri, kind)
	} finally {
		model.dispose()
	}
}

/** npm packages' types, which are the same in every workspace, so they are registered where the
 * editor registers them. Workspace script imports are left out: see `uncheckedImports`.
 * An instance per lint: one remembers each file it fetched or failed on and the budget it spent,
 * and reports neither, so a later lint could not tell what a shared one never loaded. */
async function acquireTypes(
	code: string,
	language: TsLintLanguage
): Promise<{ failedModules: Set<string>; overBudget: boolean }> {
	const failedModules = new Set<string>()
	let overBudget = false
	if (language === 'nativets') return { failedModules, overBudget }
	const ata = setupTypeAcquisition({
		projectName: 'Windmill',
		root: '',
		keepQueue: true,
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
			receivedFile: (content, path) => typescriptDefaults.addExtraLib(content, 'file://' + path),
			localFile: () => {}
		}
	})
	if (language === 'bun') await ata('import "bun-types"')
	await ata(code)
	// Registered libs reach the worker on a timer; let it fire before asking for diagnostics.
	await new Promise((resolve) => setTimeout(resolve, 0))
	return { failedModules, overBudget }
}

async function workerDiagnostics(
	uri: Uri,
	kind: 'syntactic' | 'semantic'
): Promise<WorkerDiagnostic[]> {
	// The TypeScript mode registers once the first TypeScript model exists, so the worker can be
	// briefly unavailable on a page that never had an editor.
	const giveUpAt = Date.now() + WORKER_DEADLINE_MS
	for (;;) {
		try {
			const getWorker = await getTypeScriptWorker()
			const worker = await getWorker(uri)
			const file = uri.toString()
			return (await (kind === 'syntactic'
				? worker.getSyntacticDiagnostics(file)
				: worker.getSemanticDiagnostics(file))) as WorkerDiagnostic[]
		} catch (e) {
			if (!String(e).includes('not registered') || Date.now() > giveUpAt) throw e
			await new Promise((resolve) => setTimeout(resolve, 200))
		}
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
