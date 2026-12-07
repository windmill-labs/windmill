import {
	getTypeScriptWorker,
	typescriptDefaults
} from '@codingame/monaco-vscode-standalone-typescript-language-features'
import { editor as meditor, Uri } from 'monaco-editor'
import { setupTypeAcquisition } from '$lib/ata/index'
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
	  }
	/** No diagnostics were obtained, so the code is not known to be clean. */
	| { status: 'incomplete'; reason: string }

const TYPES_DEADLINE_MS = 20_000
const WORKER_DEADLINE_MS = 20_000

let ata: ReturnType<typeof setupTypeAcquisition> | undefined
/** What type acquisition failed to download during the lint in progress. */
let ataFailures: string[] = []
let queue: Promise<unknown> = Promise.resolve()
/** Type acquisition outlives a lint that timed out waiting for it. */
let acquiring: Promise<unknown> = Promise.resolve()

/** Type-checks code with the TypeScript worker the editor uses, on a model of its own that is
 * disposed afterwards. Calls run one at a time, type acquisition included: it skips a package
 * another call is still downloading, which would leave its import untyped. */
export function lintTypescriptCode(
	workspace: string,
	code: string,
	language: TsLintLanguage
): Promise<HeadlessLintOutcome> {
	const run = queue.then(() => lint(workspace, code, language))
	queue = run.catch(() => {}).then(() => acquiring)
	return run
}

async function lint(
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
	const types = acquireTypes(code, language)
	acquiring = types.catch(() => {})
	const failures = await withDeadline(types, TYPES_DEADLINE_MS)
	if (!failures) {
		return { status: 'incomplete', reason: "the imported packages' types did not load in time" }
	}
	// A failed download leaves what it declares `any`, which hides errors.
	if (failures.length) {
		return {
			status: 'incomplete',
			reason: `some imported packages' types did not load (${[...new Set(failures)].slice(0, 3).join('; ')})`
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
		uncheckedImports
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
 * Returns what failed to download. */
async function acquireTypes(code: string, language: TsLintLanguage): Promise<string[]> {
	if (language === 'nativets') return []
	ata ??= setupTypeAcquisition({
		projectName: 'Windmill',
		root: '',
		depsParser: (c) => parseTypescriptDeps(c).filter((d) => !isTypescriptRelativePath(d)),
		logger: {
			log: () => {},
			groupCollapsed: () => {},
			groupEnd: () => {},
			error: (message) => ataFailures.push(String(message))
		},
		delegate: {
			receivedFile: (content, path) => typescriptDefaults.addExtraLib(content, 'file://' + path),
			localFile: () => {}
		}
	})
	ataFailures = []
	if (language === 'bun') await ata('import "bun-types"')
	await ata(code)
	const failures = ataFailures
	// An instance never retries a package it failed on, and stops downloading for good past its
	// 5 MB budget; both are reported as failures. Not one per lint: each setup clears the
	// download queue that open editors share.
	if (failures.length) ata = undefined
	// Registered libs reach the worker on a timer; let it fire before asking for diagnostics.
	await new Promise((resolve) => setTimeout(resolve, 0))
	return failures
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
