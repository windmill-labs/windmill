<script module>
	import '@codingame/monaco-vscode-standalone-languages'
	import '@codingame/monaco-vscode-standalone-typescript-language-features'
	import { typescriptDefaults } from '@codingame/monaco-vscode-standalone-typescript-language-features'
</script>

<script lang="ts">
	import HostWindow from '$lib/components/common/HostWindow.svelte'
	import { BROWSER } from 'esm-env'

	import { buildWsUrl } from '$lib/wsUrl'
	import { signLspRequest } from '$lib/components/debug/debugUtils'
	import {
		lastInstancePythonVersion,
		loadInstancePythonVersion,
		resolveScriptPythonVersion
	} from '$lib/pythonVersion'
	import { sendUserToast } from '$lib/toast'

	import { createEventDispatcher, getContext, onDestroy, onMount, tick, untrack } from 'svelte'

	// import libStdContent from '$lib/es6.d.ts.txt?raw'
	// import domContent from '$lib/dom.d.ts.txt?raw'

	// import denoFetchContent from '$lib/deno_fetch.d.ts.txt?raw'

	import * as vscode from 'vscode'
	// import '@codingame/monaco-vscode-typescript-basics-default-extension'
	// import '@codingame/monaco-vscode-typescript-language-features-default-extension'
	// import 'vscode/localExtensionHost'

	import { MonacoLanguageClient } from 'monaco-languageclient'

	import { toSocket, WebSocketMessageReader, WebSocketMessageWriter } from 'vscode-ws-jsonrpc'
	import { CloseAction, ErrorAction, RequestType } from 'vscode-languageclient'
	import type { MessageTransports } from 'vscode-languageclient'

	import { MonacoBinding } from 'y-monaco'
	import {
		dbSchemas,
		type DBSchema,
		codeCompletionSessionEnabled,
		lspTokenStore,
		needsSuperAdminFor,
		formatOnSave,
		vimMode,
		relativeLineNumbers
	} from '$lib/stores'

	import { editorConfig, registerWebviewPaste, updateOptions } from '$lib/editorUtils'
	import { editorFontSize } from '$lib/editorFontSize.svelte'
	import { createHash as randomHash } from '$lib/editorLangUtils'
	import DdlMigrationGuard from './DdlMigrationGuard.svelte'
	import {
		type Preview,
		ResourceService,
		type ScriptLang,
		UserService,
		WorkspaceService
	} from '$lib/gen'
	import type { Text } from 'yjs'
	import {
		initializeVscode,
		keepModelAroundToAvoidDisposalOfWorkers,
		MONACO_Y_PADDING
	} from '$lib/components/vscode'

	// import { initializeMode } from 'monaco-graphql/esm/initializeMode.js'
	// import type { MonacoGraphQLAPI } from 'monaco-graphql/esm/api.js'

	import {
		editor as meditor,
		languages,
		KeyCode,
		KeyMod,
		Uri as mUri,
		type IRange,
		type IDisposable
	} from 'monaco-editor'

	import EditorTheme from './EditorTheme.svelte'
	import {
		BIGQUERY_TYPES,
		DUCKDB_TYPES,
		MSSQL_TYPES,
		MYSQL_TYPES,
		ORACLEDB_TYPES,
		POSTGRES_TYPES,
		SNOWFLAKE_TYPES
	} from '$lib/consts'
	import { setupTypeAcquisition, type DepsToGet } from '$lib/ata/index'
	import { extraLibSession } from '$lib/ata/extraLibs'
	import { projectRoot, workspaceSdkPath } from '$lib/monaco_workers/typescriptProjects'
	import { initWasmTs, type InferAssetsSqlQueryDetails } from '$lib/infer'
	import { initVim } from './monaco_keybindings'
	import { updateSqlQueriesInWorker, waitForWorkerInitialization } from './sqlTypeService'
	import { parseTypescriptDeps } from '$lib/relative_imports'

	import { scriptLangToEditorLang } from '$lib/scripts'
	import {
		listWorkspaceMacrosCached,
		macroDefinitionSql
	} from '$lib/components/assets/workspaceMacros'
	import {
		fetchLatestSchema,
		normalizeAssetPath,
		type ContractMarker
	} from '$lib/components/assets/AssetGraph/schemaContracts'
	import * as htmllang from '$lib/svelteMonarch'
	import { conf, language } from '$lib/vueMonarch'

	import { Autocompletor } from './copilot/autocomplete/Autocompletor'
	import { AIChatEditorHandler } from './copilot/chat/monaco-adapter'
	import GlobalReviewButtons from './copilot/chat/GlobalReviewButtons.svelte'
	import AIChatInlineWidget from './copilot/chat/AIChatInlineWidget.svelte'
	import { writable } from 'svelte/store'
	import { formatResourceTypes } from './copilot/chat/script/core'
	import type { ScriptLintResult } from './copilot/chat/shared'
	import FakeMonacoPlaceHolder from './FakeMonacoPlaceHolder.svelte'
	import { editorPositionMap } from '$lib/utils'
	import { extToLang, langToExt } from '$lib/editorLangUtils'
	import { aiChatManager, type AIChatManager } from './copilot/chat/AIChatManager.svelte'
	import { canHavePreprocessor, getPreprocessorModuleCode } from '$lib/script_helpers'
	import { setMonacoTypescriptOptions } from './monacoLanguagesOptions'
	import { copilotInfo } from '$lib/aiStore'
	import { createCodeSelection, type CodeSelection, type CodeSource } from './copilot/chat/context'
	import { getOpenInSessionHandoff, withEditorFlush } from './sessions/openInSessionContext'
	import { openSourceInSession } from './sessions/sessionSwitch.svelte'
	import { getDbSchemas } from './apps/components/display/dbtable/metadata'
	import { rawAppLintStore, type MonacoLintError } from './raw_apps/lintStore'
	import { MarkerSeverity } from 'monaco-editor'
	import { resource, useDebounce, watch } from 'runed'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { registerPendingEditor } from './pendingEditorFlush'

	const operatingWorkspace = useOperatingWorkspace()
	// import EditorTheme from './EditorTheme.svelte'

	let divEl: HTMLDivElement | null = $state(null)
	let editor: meditor.IStandaloneCodeEditor | null = $state(null)
	let pasteCleanup: (() => void) | undefined = undefined

	interface Props {
		code?: string
		cmdEnterAction?: (() => void) | undefined
		formatAction?: (() => void) | undefined
		automaticLayout?: boolean
		websocketAlive?: any
		shouldBindKey?: boolean
		fixedOverflowWidgets?: boolean
		path?: string | undefined
		yContent?: Text | undefined
		awareness?: any | undefined
		folding?: boolean
		args?: Record<string, any> | undefined
		/** Schema to complete SQL against when the caller already holds it; otherwise it is
		 * looked up from `args.database`. */
		sqlSchema?: DBSchema | undefined
		useWebsockets?: boolean
		small?: boolean
		scriptLang: Preview['language'] | 'bunnative' | 'tsx' | 'jsx' | 'json' | undefined
		workflowAsCode?: boolean
		disabled?: boolean
		lineNumbersMinChars?: number
		files?: Record<string, { code: string; readonly?: boolean }> | undefined
		extraLib?: string | undefined
		/** Trailing debounce window (ms) on Monaco's onDidChangeModelContent.
		 * Each keystroke schedules (or reschedules) an `updateCode` call this
		 * far in the future. */
		changeTimeout?: number
		/** Hard ceiling (ms) on how long `updateCode` can be deferred while
		 * the user is typing continuously — measured from the FIRST
		 * keystroke of the burst (the leading fire). Without this cap,
		 * uninterrupted typing would hold the bindable `code` prop stale
		 * indefinitely and downstream consumers (autosave, lint, live
		 * preview) would never see the latest text. */
		maxChangeTimeout?: number
		loadAsync?: boolean
		key?: string | undefined
		class?: string | undefined
		/** The item an AI session is told the selected code belongs to. Unset for code of no item. */
		codeSource?: CodeSource
		/** The language an AI session is told the code is in, when `scriptLang` only colours it. */
		codeSourceLang?: CodeSelection['lang']
		enablePreprocessorSnippet?: boolean
		/** When set, enables raw app lint collection mode and reports Monaco markers to the lint store under this key */
		rawAppRunnableKey?: string | undefined
		// Used to provide typed queries in TypeScript when detecting assets
		preparedAssetsSqlQueries?: InferAssetsSqlQueryDetails[] | undefined
		// To execute preview scripts with the right worker group
		customTag?: string
		// Live schema-contract diagnostics (pipelines gap #2b): owner-scoped
		// warning markers computed by the caller (ScriptEditor's contract
		// mirror) from the buffer's asset refs vs captured producer schemas.
		// Warning severity only — contracts never block; empty clears.
		schemaContractMarkers?: ContractMarker[]
		// The code whose annotations set the Python version, when the editor shows another file:
		// a module of a multi-file script runs at its main script's version.
		pythonVersionCode?: string
	}

	let {
		code = $bindable(),
		cmdEnterAction = undefined,
		formatAction = undefined,
		automaticLayout = true,
		websocketAlive = $bindable(),
		shouldBindKey = true,
		fixedOverflowWidgets = true,
		path = undefined,
		yContent = undefined,
		awareness = undefined,
		folding = false,
		args = undefined,
		sqlSchema = undefined,
		useWebsockets = true,
		small = false,
		scriptLang,
		workflowAsCode = false,
		disabled = false,
		lineNumbersMinChars = 3,
		files = {},
		extraLib = undefined,
		changeTimeout = 500,
		maxChangeTimeout = 1000,
		loadAsync = false,
		key = undefined,
		class: clazz = undefined,
		codeSource = undefined,
		codeSourceLang = undefined,
		enablePreprocessorSnippet = false,
		rawAppRunnableKey = undefined,
		preparedAssetsSqlQueries,
		customTag,
		schemaContractMarkers = [],
		pythonVersionCode = undefined
	}: Props = $props()

	$effect.pre(() => {
		if (websocketAlive == undefined) {
			websocketAlive = {
				pyright: false,
				ruff: false,
				deno: false,
				go: false,
				shellcheck: false
			}
		}
	})

	let lang = $state(scriptLangToEditorLang(untrack(() => scriptLang)))

	// On a postgres script targeting a datatable, DDL statements are intercepted
	// on run (cmd+enter) and offered as migrations instead.
	let datatableForMigrations = $derived(
		scriptLang === 'postgresql' &&
			typeof args?.database === 'string' &&
			args.database.startsWith('datatable://')
			? args.database.slice('datatable://'.length).split('/')[0]
			: undefined
	)
	let ddlGuard = $state<DdlMigrationGuard | undefined>(undefined)

	// Run the DDL migration guard against the current code. Returns false when the
	// user cancels (the run must be aborted); may rewrite the code (migrated
	// statements stripped). Exported so run paths that bypass the Monaco
	// Cmd+Enter binding (e.g. the Test button) can guard too.
	export async function guardDdlBeforeRun(): Promise<boolean> {
		if (datatableForMigrations && ddlGuard) {
			const res = await ddlGuard.guard(getCode())
			if (!res.proceed) return false
			if (res.code !== getCode()) setCode(res.code)
		}
		return true
	}

	async function runCmdEnterWithDdlGuard() {
		if (!(await guardDdlBeforeRun())) return
		cmdEnterAction?.()
	}

	let filePath = $state(computePath(untrack(() => path)))

	let initialPath: string | undefined = $state(untrack(() => path))

	let websockets: WebSocket[] = []
	let languageClients: MonacoLanguageClient[] = []
	let websocketInterval: number | undefined
	let lastWsAttempt: Date = new Date()
	let nbWsAttempt = 0
	let disposeMethod: (() => void) | undefined
	const absolutePathExtraLibs = new Map<string, { dispose: () => void }>()
	const dispatch = createEventDispatcher()
	// Set by the sessions pane; undefined everywhere else. ⌘L targets it so the
	// shortcut reaches the chat the user is actually looking at. Read directly
	// rather than via getAiChatManager(), which collapses "no session" into the
	// singleton — the distinction is what tells ⌘L whether a pane exists to open.
	const sessionScopedChatManager = getContext<AIChatManager | undefined>('aiChatManager')
	// Autocomplete in a session's editor follows the session's workspace, not the tab's.
	const completionInfo = $derived(
		sessionScopedChatManager ? sessionScopedChatManager.aiInfo : $copilotInfo
	)
	const sessionHandoff = getOpenInSessionHandoff()
	const inIframe = BROWSER && window.self !== window.top
	// The item's own hand-off: one of another kind is an outer editor's.
	const handoffSource = $derived.by(() => {
		if (!codeSource) return undefined
		const source = sessionHandoff?.source(
			codeSource.kind === 'flow' ? { moduleId: codeSource.part } : undefined
		)
		return source?.target?.kind === codeSource.kind ? source : undefined
	})
	// The path the item's draft is stored under, which the session's tools read it by.
	const codePath = $derived(handoffSource?.target?.path || codeSource?.path)
	// In a session, ⌘K goes to its chat instead.
	const newSessionSource = $derived(
		sessionScopedChatManager || inIframe || !$copilotInfo.enabled ? undefined : handoffSource
	)
	// let graphqlService: MonacoGraphQLAPI | undefined = undefined

	let fetchedDbSchema: DBSchema | undefined = $state(undefined)
	let dbSchema: DBSchema | undefined = $derived(sqlSchema ?? fetchedDbSchema)

	let destroyed = false
	let reloadSeq = 0
	const uri = computeUri(
		untrack(() => filePath),
		untrack(() => scriptLang)
	)

	console.log('uri', uri)

	function computeUri(filePath: string, scriptLang: string | undefined) {
		let file
		if (filePath.includes('.')) {
			file = filePath
		} else {
			file = `${filePath}.${scriptLang == 'tsx' ? 'tsx' : langToExt(lang)}`
		}
		if (file.startsWith('/')) {
			file = file.slice(1)
		}
		return !['deno', 'go', 'python3'].includes(scriptLang ?? '')
			? `${projectRoot(scriptLang)}/${file}`
			: `file:///tmp/monaco/${file}`
	}

	function computePath(path: string | undefined): string {
		if (
			['deno', 'go', 'python3'].includes(scriptLang ?? '') ||
			path == '' ||
			path == undefined //||path.startsWith('/')
		) {
			return randomHash()
		} else {
			// console.log('path', path)
			return path as string
		}
	}

	export function switchToFile(path: string, value: string, lang: string) {
		if (editor) {
			const uri = mUri.parse(path)
			console.log('switching to file', path, lang)
			// vscode.workspace.fs.writeFile(uri, new TextEncoder().encode(value))
			let nmodel = meditor.getModel(uri)
			if (nmodel) {
				console.log('using existing model', path)
				editor.setModel(nmodel)
			} else {
				console.log('creating model', path)
				nmodel = meditor.createModel(value, lang, uri)
				editor.setModel(nmodel)
			}
			model = nmodel
			setTypescriptExtraLibs()
		}
	}

	let valueAfterDispose: string | undefined = undefined
	export function getCode(): string {
		if (valueAfterDispose != undefined) {
			return valueAfterDispose
		}
		return editor?.getValue() ?? ''
	}

	export function getModel(): meditor.IEditorModel | undefined {
		return editor?.getModel() ?? undefined
	}

	export function insertAtCursor(code: string): void {
		if (editor) {
			editor.trigger('keyboard', 'type', { text: code })
		}
	}

	export function insertAtCurrentLine(code: string): void {
		if (editor) {
			insertAtLine(code, editor.getPosition()?.lineNumber ?? 0)
		}
	}

	export function arrowDown(): void {
		if (editor) {
			let pos = editor.getPosition()
			if (pos) {
				editor.setPosition({ lineNumber: pos.lineNumber + 1, column: pos.column })
			}
		}
	}

	export function backspace(): void {
		if (editor) {
			editor.trigger('keyboard', 'deleteLeft', {})
		}
	}

	export function insertAtBeginning(code: string): void {
		if (editor) {
			const range = { startLineNumber: 1, startColumn: 1, endLineNumber: 1, endColumn: 1 }
			const op = { range: range, text: code, forceMoveMarkers: true }
			editor.executeEdits('external', [op])
		}
	}

	export function insertAtLine(code: string, line: number): void {
		if (editor) {
			const range = { startLineNumber: line, startColumn: 1, endLineNumber: line, endColumn: 1 }
			const op = { range: range, text: code, forceMoveMarkers: true }
			editor.executeEdits('external', [op])
		}
	}

	/** The selected lines, whole, or the cursor's line. */
	function getCodeSelection(): CodeSelection | undefined {
		const selection = editor?.getSelection()
		const model = editor?.getModel()
		if (!selection || !model || !codeSource || !codePath || !scriptLang) return undefined
		const { startLineNumber: startLine, endLineNumber, endColumn } = selection
		// A selection dragged to the start of a line holds none of it.
		const endLine =
			endColumn === 1 && endLineNumber > startLine ? endLineNumber - 1 : endLineNumber
		return createCodeSelection(
			{ ...codeSource, path: codePath },
			{
				startLine,
				endLine,
				content: model.getValueInRange({
					startLineNumber: startLine,
					startColumn: 1,
					endLineNumber: endLine,
					endColumn: model.getLineMaxColumn(endLine)
				}),
				lang: codeSourceLang ?? (scriptLang as CodeSelection['lang'])
			}
		)
	}

	async function sendInlinePrompt(prompt: string): Promise<boolean> {
		const selection = getCodeSelection()
		if (!selection || !newSessionSource) return false
		try {
			await openSourceInSession(withEditorFlush(newSessionSource, flushPendingChanges), {
				seedPrompt: prompt,
				autoSend: true,
				seedPick: selection
			})
		} catch (e) {
			sendUserToast(e instanceof Error ? e.message : String(e), true)
			return false
		}
		closeAIInlineWidget()
		return true
	}

	/** Go to the session's chat, with the selected lines. Outside a session no chat is on screen. */
	function attachSelectionToChat() {
		if (!sessionScopedChatManager) return
		const selection = editor?.getSelection()?.isEmpty() ? undefined : getCodeSelection()
		if (selection) {
			sessionScopedChatManager.attachCodeSelection(selection)
		} else {
			sessionScopedChatManager.focusInput()
		}
	}

	export function onDidChangeCursorSelection(f: (e: meditor.ICursorSelectionChangedEvent) => void) {
		if (editor) {
			return editor.onDidChangeCursorSelection(f)
		}
	}

	export function show(): void {
		divEl?.classList.remove('hidden')
	}

	export function hide(): void {
		divEl?.classList.add('hidden')
	}

	export function setCode(ncode: string, noHistory: boolean = false): void {
		// Track whether the code actually changed before updating.
		const changed = code != ncode
		if (changed) {
			code = ncode
		}

		// setCode is an authoritative overwrite (reset, AI apply, module switch).
		// Cancel any in-flight keystroke debounce first: otherwise alignCodeWithEditor
		// skips on the `timeoutModel` guard (leaving Monaco stale), and the pending
		// updateCode later reads the old buffer and writes it back over `ncode`.
		cancelPendingChanges()
		alignCodeWithEditor(!noHistory)
		// Dispatch change immediately when code actually changed. This ensures
		// callers like the Reset button and copilot trigger on:change handlers.
		// The debounced onDidChangeModelContent handler will no-op since code
		// will already match by the time it fires.
		if (changed) {
			dispatch('change', ncode)
		}
		updateRawAppLintDiagnostics()
	}

	/** Collect Monaco markers and update the raw app lint store */
	function updateRawAppLintDiagnostics(): void {
		if (!rawAppRunnableKey || !model) return
		const markers = meditor.getModelMarkers({ resource: model.uri })
		const lintErrors: MonacoLintError[] = markers
			.filter((m) => m.severity === MarkerSeverity.Error || m.severity === MarkerSeverity.Warning)
			.map((m) => ({
				message: m.message,
				severity: m.severity === MarkerSeverity.Error ? 'error' : 'warning',
				startLineNumber: m.startLineNumber,
				startColumn: m.startColumn,
				endLineNumber: m.endLineNumber,
				endColumn: m.endColumn
			}))
		rawAppLintStore.setDiagnostics(rawAppRunnableKey, lintErrors)
	}

	function updateCode() {
		const ncode = getCode()
		if (code == ncode) {
			return
		}
		code = ncode
		lastEditorCode = ncode
		dispatch('change', ncode)
	}

	/** Force-materialize the latest Monaco content into the bindable
	 * `code` prop right now, bypassing the trailing debounce. Use for
	 * explicit "save now" shortcuts (Ctrl/Cmd+S) — without this, anything
	 * the user typed within the last `changeTimeout` ms is still sitting
	 * in Monaco's buffer and downstream consumers (autosave, lint) won't
	 * see it. Clears the chain state so the next keystroke after this
	 * flush is a fresh leading fire. */
	export function flushPendingChanges(): void {
		cancelPendingChanges()
		updateCode()
	}

	/** Discard any in-flight keystroke debounce without materializing it, so a
	 * deferred updateCode can't fire later. Resets chain state to a fresh leading
	 * fire on the next keystroke. */
	function cancelPendingChanges(): void {
		if (timeoutModel !== undefined) {
			clearTimeout(timeoutModel)
			timeoutModel = undefined
		}
		changeChainStart = undefined
	}

	// Same guards as the unmount flush below: only when a keystroke is actually pending.
	const unregisterPending = registerPendingEditor({
		flushPendingChanges: () => {
			if (editor && timeoutModel !== undefined) flushPendingChanges()
		}
	})
	onDestroy(unregisterPending)

	export function append(code: string): void {
		if (editor) {
			const lineCount = editor.getModel()?.getLineCount() || 0
			const lastLineLength = editor.getModel()?.getLineLength(lineCount) || 0
			const range: IRange = {
				startLineNumber: lineCount,
				startColumn: lastLineLength + 1,
				endLineNumber: lineCount,
				endColumn: lastLineLength + 1
			}
			editor.executeEdits('append', [
				{
					range,
					text: code,
					forceMoveMarkers: true
				}
			])
			editor.revealLine(lineCount)
		}
	}

	export async function format() {
		if (editor) {
			updateCode()
			if (lang != 'shell' && lang != 'nu') {
				if ($formatOnSave != false) {
					if (scriptLang == 'deno' && languageClients.length > 0) {
						languageClients.forEach(async (x) => {
							let edits = await x.sendRequest(new RequestType('textDocument/formatting'), {
								textDocument: { uri },
								options: {
									tabSize: 2,
									insertSpaces: true
								}
							})
							console.debug(edits)
							if (Array.isArray(edits)) {
								edits = edits.map((edit) =>
									edit.range.start != undefined &&
									edit.range.end != undefined &&
									edit.newText != undefined
										? {
												range: {
													startLineNumber: edit.range.start.line + 1,
													startColumn: edit.range.start.character + 1,
													endLineNumber: edit.range.end.line + 1,
													endColumn: edit.range.end.character + 1
												},
												text: edit.newText
											}
										: {}
								)
								//@ts-ignore
								editor?.executeEdits('fmt', edits)
							}
						})
					} else {
						await editor?.getAction('editor.action.formatDocument')?.run()
					}
				}
				updateCode()
			}
			if (formatAction) {
				formatAction()
			}
		}
	}

	export function getScriptLang(): string | undefined {
		return scriptLang
	}

	export function getEditor(): meditor.IStandaloneCodeEditor | null {
		return editor
	}

	/** Get lint errors and warnings from the Monaco editor */
	export function getLintErrors(): ScriptLintResult {
		if (!model) {
			return { errorCount: 0, warningCount: 0, errors: [], warnings: [] }
		}

		const markers = meditor.getModelMarkers({ resource: model.uri })
		const errors = markers.filter((m) => m.severity === MarkerSeverity.Error)
		const warnings = markers.filter((m) => m.severity === MarkerSeverity.Warning)

		return {
			errorCount: errors.length,
			warningCount: warnings.length,
			errors,
			warnings
		}
	}

	let sqlTypeCompletor: IDisposable | undefined = $state(undefined)
	let resultCollectionCompletor: IDisposable | undefined = $state(undefined)

	function addSqlTypeCompletions() {
		sqlTypeCompletor?.dispose()
		resultCollectionCompletor?.dispose()

		resultCollectionCompletor = languages.registerCompletionItemProvider('sql', {
			triggerCharacters: ['='],
			provideCompletionItems: function (model, position) {
				const lineContent = model.getLineContent(position.lineNumber)
				const match = lineContent.match(/^--\s*result_collection=/)
				if (!match) {
					return { suggestions: [] }
				}
				const word = model.getWordUntilPosition(position)
				const range = {
					startLineNumber: position.lineNumber,
					endLineNumber: position.lineNumber,
					startColumn: word.startColumn,
					endColumn: word.endColumn
				}
				const suggestions = [
					'last_statement_all_rows',
					'last_statement_first_row',
					'last_statement_all_rows_scalar',
					'last_statement_first_row_scalar',
					'all_statements_all_rows',
					'all_statements_first_row',
					'all_statements_all_rows_scalar',
					'all_statements_first_row_scalar'
				].map((label) => ({
					label: label,
					kind: languages.CompletionItemKind.Function,
					insertText: label,
					range,
					sortText: 'a'
				}))
				return { suggestions }
			}
		})
		sqlTypeCompletor = languages.registerCompletionItemProvider('sql', {
			triggerCharacters: scriptLang === 'postgresql' ? [':'] : ['('],
			provideCompletionItems: function (model, position) {
				const lineUntilPosition = model.getValueInRange({
					startLineNumber: position.lineNumber,
					startColumn: 1,
					endLineNumber: position.lineNumber,
					endColumn: position.column
				})
				let suggestions: languages.CompletionItem[] = []
				if (
					scriptLang === 'postgresql'
						? lineUntilPosition.endsWith('::')
						: lineUntilPosition.match(/^-- .* \(/)
				) {
					const word = model.getWordUntilPosition(position)
					const range = {
						startLineNumber: position.lineNumber,
						endLineNumber: position.lineNumber,
						startColumn: word.startColumn,
						endColumn: word.endColumn
					}
					suggestions = (
						scriptLang === 'postgresql'
							? POSTGRES_TYPES
							: scriptLang === 'mysql'
								? MYSQL_TYPES
								: scriptLang === 'snowflake'
									? SNOWFLAKE_TYPES
									: scriptLang === 'bigquery'
										? BIGQUERY_TYPES
										: scriptLang === 'mssql'
											? MSSQL_TYPES
											: scriptLang === 'oracledb'
												? ORACLEDB_TYPES
												: scriptLang === 'duckdb'
													? DUCKDB_TYPES
													: []
					).map((t) => ({
						label: t,
						kind: languages.CompletionItemKind.Function,
						insertText: t,
						range: range,
						sortText: 'a'
					}))
				}
				return {
					suggestions
				}
			}
		})
	}

	let workspaceMacroCompletor: IDisposable | undefined = undefined

	// Workspace DuckDB macros (deployed `// macros` libraries): suggest each
	// macro while typing an identifier, with its signature + body as docs and
	// a snippet insert that parks the cursor inside the call parens. Fetched
	// via a short-TTL cache — macros are late-bound, so mild staleness is fine.
	async function addWorkspaceMacroCompletions() {
		workspaceMacroCompletor?.dispose()
		const workspace = $operatingWorkspace
		if (!workspace) return
		let macros: Awaited<ReturnType<typeof listWorkspaceMacrosCached>> = []
		try {
			macros = await listWorkspaceMacrosCached(workspace)
		} catch (e) {
			console.error('error listing workspace macros', e)
			return
		}
		if (macros.length === 0) return
		workspaceMacroCompletor = languages.registerCompletionItemProvider('sql', {
			provideCompletionItems: function (model, position) {
				const word = model.getWordUntilPosition(position)
				const range = {
					startLineNumber: position.lineNumber,
					endLineNumber: position.lineNumber,
					startColumn: word.startColumn,
					endColumn: word.endColumn
				}
				const suggestions = macros.map((m) => ({
					label: `${m.name}(${m.params})`,
					kind: m.is_table
						? languages.CompletionItemKind.Interface
						: languages.CompletionItemKind.Function,
					detail: `${m.is_table ? 'table macro' : 'macro'} · ${m.provider_path}`,
					documentation: {
						value: '```sql\n' + macroDefinitionSql(m) + '\n```'
					},
					insertText: `${m.name}($0)`,
					insertTextRules: languages.CompletionItemInsertTextRule.InsertAsSnippet,
					filterText: m.name,
					range,
					sortText: 'b' + m.name
				}))
				return { suggestions }
			}
		})
	}

	let schemaContractCompletor: IDisposable | undefined = undefined

	// Column-name completion for pipeline annotation refs (`// column out <-
	// ducklake://lake/orders.|`, `// data_test relationships col ->
	// ducklake://lake/customers.|`): suggests the referenced asset's *captured*
	// columns (with types) so a broken ref never gets typed — the prevention
	// side of the schema-contract check. Only fires on annotation comment lines
	// with a ducklake URI right before the cursor's `.`; schemas come from the
	// short-TTL contract cache, so per-keystroke cost is a map lookup.
	function addSchemaContractCompletions() {
		schemaContractCompletor?.dispose()
		schemaContractCompletor = languages.registerCompletionItemProvider(lang, {
			triggerCharacters: ['.'],
			provideCompletionItems: async function (model, position) {
				// Read the store per request, not at registration — the provider
				// outlives a workspace switch.
				const workspace = $operatingWorkspace
				if (!workspace) return { suggestions: [] }
				const before = model.getLineContent(position.lineNumber).slice(0, position.column - 1)
				if (!/^\s*(\/\/|--|#)\s*(column|data_test|on|materialize)\b/.test(before)) {
					return { suggestions: [] }
				}
				const uri = before.match(/ducklake:\/\/([\w/.{}-]+?)\.$/)
				if (!uri) return { suggestions: [] }
				const schema = await fetchLatestSchema(workspace, normalizeAssetPath(uri[1]))
				if (!schema) return { suggestions: [] }
				const word = model.getWordUntilPosition(position)
				const range = {
					startLineNumber: position.lineNumber,
					endLineNumber: position.lineNumber,
					startColumn: word.startColumn,
					endColumn: word.endColumn
				}
				return {
					suggestions: schema.columns.map((c) => ({
						label: c.name,
						kind: languages.CompletionItemKind.Field,
						detail: `${c.type} · captured schema v${schema.version}`,
						insertText: c.name,
						range,
						sortText: 'a' + c.name
					}))
				}
			}
		})
	}

	let sqlSchemaCompletor: IDisposable | undefined = undefined

	async function updateSchema(newSchemaRes: string | undefined) {
		if (typeof newSchemaRes === 'string') {
			const resourcePath = newSchemaRes.replace('$res:', '')
			fetchedDbSchema = $dbSchemas[resourcePath]
			if (fetchedDbSchema === undefined) {
				$dbSchemas[resourcePath] = await getDbSchemas(
					lang === 'graphql' ? 'graphql' : (scriptLang ?? ''),
					resourcePath,
					$operatingWorkspace,
					(e) => console.error(`error getting ${lang} (${scriptLang}) db schema`, e),
					{ customTag }
				)
			}
			fetchedDbSchema = $dbSchemas[resourcePath]
		} else {
			fetchedDbSchema = undefined
		}
	}

	function disposeSqlSchemaCompletor() {
		sqlSchemaCompletor?.dispose()
	}
	function disposeGaphqlService() {
		// graphqlService = undefined
	}

	function addDBSchemaCompletions() {
		const { lang: schemaLang, schema } = dbSchema || {}
		if (!schemaLang || !schema) {
			return
		}
		console.log('adding db schema completions', schemaLang)
		if (schemaLang === 'graphql') {
			//graphql depreciated until https://github.com/graphql/graphiql/issues/4104 is fixed with monaco > 0.52.2
			// languages.register({ id: 'graphql' })
			// graphqlService ||= initializeMode()
			// console.log('setting schema config', schema)
			// graphqlService?.setSchemaConfig([
			// 	{
			// 		uri: 'my-schema.graphql',
			// 		introspectionJSON: schema
			// 	}
			// ])
		} else {
			if (sqlSchemaCompletor) {
				sqlSchemaCompletor.dispose()
			}
			sqlSchemaCompletor = languages.registerCompletionItemProvider('sql', {
				triggerCharacters: ['.', ' ', '('],
				provideCompletionItems: function (model, position) {
					// Registered for the whole `sql` language: every other mounted SQL editor
					// would otherwise add its own schema's suggestions to this one's.
					if (model !== editor?.getModel()) return { suggestions: [] }
					const textUntilPosition = model.getValueInRange({
						startLineNumber: 1,
						startColumn: 1,
						endLineNumber: position.lineNumber,
						endColumn: position.column
					})
					const word = model.getWordUntilPosition(position)
					const range = {
						startLineNumber: position.lineNumber,
						endLineNumber: position.lineNumber,
						startColumn: word.startColumn,
						endColumn: word.endColumn
					}
					let suggestions: languages.CompletionItem[] = []
					const noneMatch = textUntilPosition.match(/(?:add|create table)\s/i)
					if (noneMatch) {
						return {
							suggestions
						}
					}
					for (const schemaKey in schema) {
						suggestions.push({
							label: schemaKey,
							detail: 'schema',
							kind: languages.CompletionItemKind.Function,
							insertText: schemaKey,
							range: range,
							sortText: 'z'
						})
						for (const tableKey in schema[schemaKey]) {
							suggestions.push({
								label: tableKey,
								detail: `table (${schemaKey})`,
								kind: languages.CompletionItemKind.Function,
								insertText: tableKey,
								range: range,
								sortText: 'y'
							})
							const noColsMatch = textUntilPosition.match(
								/(?:from|insert into|update|table)\s(?![\s\S]*(\b(where|order by|group by|values|set|column)\b|\())/i
							)
							if (!noColsMatch) {
								for (const columnKey in schema[schemaKey][tableKey]) {
									suggestions.push({
										label: columnKey,
										detail: `${schema[schemaKey][tableKey][columnKey]['type']} (${schemaKey}.${tableKey})`,
										kind: languages.CompletionItemKind.Function,
										insertText: columnKey,
										range: range,
										sortText: 'x'
									})
								}
							}
							if (textUntilPosition.match(new RegExp(`${tableKey}.$`, 'i'))) {
								suggestions = suggestions.filter((x) =>
									x.detail?.includes(`(${schemaKey}.${tableKey})`)
								)
								return {
									suggestions
								}
							}
						}
						if (textUntilPosition.match(new RegExp(`${schemaKey}.$`, 'i'))) {
							suggestions = suggestions.filter((x) => x.detail === `table (${schemaKey})`)
							return {
								suggestions
							}
						}
					}
					return {
						suggestions
					}
				}
			})
		}
	}

	let preprocessorCompletor: IDisposable | undefined = undefined
	function addPreprocessorCompletions(lang: string) {
		if (preprocessorCompletor) {
			preprocessorCompletor.dispose()
		}

		const windmillLang = lang === 'typescript' ? 'deno' : lang === 'python' ? 'python3' : lang
		const preprocessorCode = getPreprocessorModuleCode(windmillLang as ScriptLang)

		if (!preprocessorCode) {
			return
		}

		preprocessorCompletor = languages.registerCompletionItemProvider(lang, {
			provideCompletionItems: function (model, position) {
				const word = model.getWordUntilPosition(position)

				if (word.word.length >= 3 && 'preprocessor'.startsWith(word.word)) {
					const range = {
						startLineNumber: position.lineNumber,
						endLineNumber: position.lineNumber,
						startColumn: word.startColumn,
						endColumn: word.endColumn
					}
					return {
						suggestions: [
							{
								label: 'preprocessor (windmill)',
								kind: languages.CompletionItemKind.Function,
								insertTextRules: languages.CompletionItemInsertTextRule.InsertAsSnippet,
								insertText: preprocessorCode,
								range,
								additionalTextEdits: [
									{
										range: {
											startLineNumber: position.lineNumber,
											endLineNumber: position.lineNumber,
											startColumn: 0,
											endColumn: word.startColumn
										},
										text: ''
									}
								]
							}
						]
					}
				}

				return {
					suggestions: []
				}
			}
		})
	}

	let reviewingChanges = $state(writable(false))
	let aiChatEditorHandler: AIChatEditorHandler | undefined = $state(undefined)

	// Inline ai chat widget
	let showInlineAIChat = $state(false)

	export async function reviewAppliedCode(
		originalCode: string,
		opts?: { onFinishedReview?: () => void }
	) {
		await aiChatEditorHandler?.reviewChanges(originalCode, {
			mode: 'revert',
			onFinishedReview: opts?.onFinishedReview
		})
	}

	export function getAiChatEditorHandler() {
		return aiChatEditorHandler
	}

	function addChatHandler(editor: meditor.IStandaloneCodeEditor) {
		try {
			aiChatEditorHandler = new AIChatEditorHandler(editor)
			reviewingChanges = aiChatEditorHandler.reviewingChanges
		} catch (err) {
			console.error('Could not add chat handler', err)
		}
	}

	let autocompletor: Autocompletor | undefined = $state(undefined)

	function addAutoCompletor(
		editor: meditor.IStandaloneCodeEditor,
		scriptLang: ScriptLang | 'bunnative' | 'jsx' | 'tsx' | 'json',
		workflowAsCode: boolean
	) {
		if (autocompletor) {
			autocompletor.dispose()
		}
		const session = sessionScopedChatManager
		autocompletor = new Autocompletor(editor, scriptLang, {
			workflowAsCode,
			sessionTarget: session ? () => session.loadedSessionAiTarget : undefined
		})
	}

	const outputChannel = {
		name: 'Language Server Client',
		appendLine: (msg: string) => {
			console.log(msg)
		},
		append: (msg: string) => {
			console.log(msg)
		},
		clear: () => {},
		replace: () => {},
		show: () => {},
		hide: () => {},
		dispose: () => {}
	}

	export async function reloadWebsocket() {
		// closeWebsockets() and the signing round-trip below are both async, so overlapping
		// (re)connects can interleave. Claim a generation up front; after the awaits, only the
		// latest proceeds, so a superseded call never opens a second set of language clients.
		const thisReload = ++reloadSeq
		await closeWebsockets()

		if (!useWebsockets || !(lang == 'python' || lang == 'go' || lang == 'shell')) {
			return
		}
		console.log('reloadWebsocket')

		function createLanguageClient(
			transports: MessageTransports,
			name: string,
			initializationOptions: any,
			middlewareOptions: ((params, token, next) => any) | undefined
		) {
			const client = new MonacoLanguageClient({
				name: name,
				messageTransports: transports,
				clientOptions: {
					outputChannel,
					// A Python session lints at this script's version, so it must not also sync
					// the other Python models on the page (hidden session tabs keep theirs).
					documentSelector:
						lang === 'python'
							? [{ language: lang, pattern: vscode.Uri.parse(uri).fsPath }]
							: [lang],
					errorHandler: {
						error: () => ({ action: ErrorAction.Continue }),

						closed: () => ({
							action: CloseAction.Restart
						})
					},
					markdown: {
						isTrusted: true
					},
					workspaceFolder:
						name != 'deno'
							? {
									uri: vscode.Uri.parse(uri),
									name: 'windmill',
									index: 0
								}
							: undefined,
					initializationOptions,
					middleware: {
						workspace: {
							configuration:
								middlewareOptions ??
								((params, token, next) => {
									return [{ enabled: true }]
								})
						}
					}
				}
			})
			return client
		}

		async function connectToLanguageServer(
			url: string,
			name: string,
			initOptions: any,
			middlewareOptions: any
		) {
			try {
				const webSocket = new WebSocket(url)
				websockets.push(webSocket)
				webSocket.onopen = async () => {
					const socket = toSocket(webSocket)
					const reader = new WebSocketMessageReader(socket)
					const writer = new WebSocketMessageWriter(socket)
					const languageClient = createLanguageClient(
						{ reader, writer },
						name,
						initOptions,
						middlewareOptions
					)
					// if (middlewareOptions != undefined) {
					// 	languageClient.registerNotUsedFeatures()
					// }

					const om = webSocket.onmessage
					webSocket.onmessage = (e) => {
						om && om.apply(webSocket, [e])
						if (destroyed) {
							webSocket.close()
							console.log('Stopping client early because of mismatch')
						}
					}

					languageClients.push(languageClient)

					// HACK ALERT: for some reasons, the client need to be restarted to take into account the 'go get <dep>' command
					// the only way I could figure out to listen for this event is this. I'm sure there is a better way to do this
					if (name == 'go') {
						const om = webSocket.onmessage
						webSocket.onmessage = (e) => {
							om && om.apply(webSocket, [e])
							const js = JSON.parse(e.data)
							if (js.method == 'window/showMessage' && js.params.message == 'completed') {
								console.log('reloading websocket after go get')
								reloadWebsocket()
							}
						}
					}
					reader.onClose(async () => {
						try {
							console.log('CLOSE')
							websocketAlive[name] = false
							await languageClient.stop()
						} catch (err) {
							console.error(err)
						}
					})
					socket.onClose((_code, _reason) => {
						websocketAlive[name] = false
					})

					try {
						console.log('starting client')
						await languageClient.start()
						// for python we want to use the pyright client for signature help, not ruff
						if (lang !== 'python' || (lang === 'python' && name == 'pyright')) {
							autocompletor?.setLanguageClient(languageClient)
						}
						console.log('started client')
					} catch (err) {
						console.log('err at client')
						console.error(err)
						return
					}

					lastWsAttempt = new Date()
					nbWsAttempt = 0
					websocketAlive[name] = true
				}
			} catch (err) {
				console.error(`connection to ${name} language server failed`)
			}
		}

		if (useWebsockets) {
			const pythonVersion = lang === 'python' ? await scriptPythonVersion() : undefined
			// Signed afresh on every (re)connection: the windmill_extra gateway checks it at
			// connect time and it expires within a minute. A connection without one is still
			// attempted, for an extra image that does not require it.
			let lspToken: string | undefined
			try {
				lspToken = await signLspRequest($operatingWorkspace ?? '')
			} catch (err) {
				console.warn('could not sign a language server session', err)
			}
			// After the signing round-trip, bail if the editor was destroyed (onDestroy tore the
			// sockets and interval down) or a newer reload superseded this one.
			if (destroyed || thisReload !== reloadSeq) return
			lspPythonVersion = pythonVersion
			const lspUrl = (path: string) =>
				lspToken ? `${buildWsUrl(path)}?token=${encodeURIComponent(lspToken)}` : buildWsUrl(path)

			if (lang === 'python') {
				await connectToLanguageServer(
					lspUrl('/ws/pyright'),
					'pyright',
					{ pythonVersion },
					(params, token, next) => {
						if (params.items.find((x) => x.section === 'python')) {
							return [
								{
									analysis: {
										useLibraryCodeForTypes: true,
										autoImportCompletions: true,
										diagnosticSeverityOverrides: { reportMissingImports: 'none' },
										typeCheckingMode: 'basic'
									}
								}
							]
						}
						if (params.items.find((x) => x.section === 'python.analysis')) {
							return [
								{
									useLibraryCodeForTypes: true,
									autoImportCompletions: true,
									diagnosticSeverityOverrides: { reportMissingImports: 'none' },
									typeCheckingMode: 'basic'
								}
							]
						}
						return next(params, token)
					}
				)

				// `ruff server` resolves settings per workspace folder, and the folder registered
				// below is the document URI rather than a directory containing it, so a ruff.toml
				// on disk never applies unless named here (written by lsp/pyls_launcher.py).
				connectToLanguageServer(
					lspUrl('/ws/ruff'),
					'ruff',
					{ settings: { configuration: '/tmp/monaco/ruff.toml' }, pythonVersion },
					undefined
				)
			} else if (lang === 'go') {
				connectToLanguageServer(
					lspUrl('/ws/go'),
					'go',
					{
						'build.allowImplicitNetworkAccess': true
					},
					undefined
				)
			} else if (lang === 'shell') {
				connectToLanguageServer(
					lspUrl('/ws/diagnostic'),
					'shellcheck',
					{
						linters: {
							shellcheck: {
								command: 'shellcheck',
								debounce: 100,
								args: ['--format=gcc', '-'],
								offsetLine: 0,
								offsetColumn: 0,
								sourceName: 'shellcheck',
								formatLines: 1,
								formatPattern: [
									'^[^:]+:(\\d+):(\\d+):\\s+([^:]+):\\s+(.*)$',
									{
										line: 1,
										column: 2,
										message: 4,
										security: 3
									}
								],
								securities: {
									error: 'error',
									warning: 'warning',
									note: 'info'
								}
							}
						},
						filetypes: {
							shell: 'shellcheck'
						}
					},
					undefined
				)
			} else {
				closeWebsockets()
			}

			websocketInterval && clearInterval(websocketInterval)
			websocketInterval = setInterval(() => {
				if (document.visibilityState == 'visible') {
					if (
						!lastWsAttempt ||
						(new Date().getTime() - lastWsAttempt.getTime() > 60000 && nbWsAttempt < 2)
					) {
						if (
							!websocketAlive.pyright &&
							!websocketAlive.go &&
							!websocketAlive.shellcheck &&
							!websocketAlive.ruff &&
							scriptLang != 'bun' &&
							scriptLang != 'tsx' &&
							scriptLang != 'deno'
						) {
							console.log('reconnecting to language servers')
							lastWsAttempt = new Date()
							nbWsAttempt++
							reloadWebsocket()
						} else {
							if (nbWsAttempt >= 2) {
								sendUserToast('Giving up on establishing smart assistant connection', true)
								clearInterval(websocketInterval)
							}
						}
					}
				}
			}, 5000)
		}
	}

	let pathTimeout: number | undefined = undefined

	// The version the Python language servers were started with: neither applies a new one
	// mid-session, so a change of it reconnects them.
	let lspPythonVersion: string | undefined = undefined
	let pythonVersionTimeout: number | undefined = undefined

	async function scriptPythonVersion() {
		return resolveScriptPythonVersion(pythonVersionCode ?? getCode(), await loadInstancePythonVersion())
	}

	// Edits re-resolve against the setting value already read: it changes rarely, and connecting
	// and the page becoming visible again read it afresh.
	async function reloadIfPythonVersionChanged(readSetting: boolean) {
		if (!useWebsockets || lang !== 'python' || destroyed) return
		const version = readSetting
			? await scriptPythonVersion()
			: resolveScriptPythonVersion(pythonVersionCode ?? getCode(), lastInstancePythonVersion())
		if (version !== lspPythonVersion) {
			reloadWebsocket()
		}
	}

	let yPadding = MONACO_Y_PADDING

	function getHostname() {
		return BROWSER ? window.location.protocol + '//' + window.location.host : 'SSR'
	}

	function handlePathChange() {
		console.log('path changed, reloading language server', initialPath, path)
		initialPath = path
		pathTimeout && clearTimeout(pathTimeout)
		ata = undefined
		pathTimeout = setTimeout(reloadWebsocket, 1000)
	}

	async function closeWebsockets() {
		console.debug(`disposing ${websockets.length} language clients and closing websockets`)
		for (const x of languageClients) {
			try {
				await x.dispose()
			} catch (err) {
				console.debug('error disposing language client', err)
			}
		}
		languageClients = []

		for (const x of websockets) {
			try {
				await x.close()
			} catch (err) {
				console.debug('error closing websocket', err)
			}
		}

		console.debug('done closing websockets')
		websockets = []
		websocketInterval && clearInterval(websocketInterval)
	}

	// let widgets: HTMLElement | undefined = document.getElementById('monaco-widgets-root') ?? undefined
	let model: meditor.ITextModel | undefined = $state(undefined)

	let monacoBinding: MonacoBinding | undefined = $state(undefined)

	let initialized = $state(false)
	let ata: ((s: string | DepsToGet) => void) | undefined = undefined
	let ataLibs = extraLibSession()

	let statusDiv: Element | null = $state(null)

	function saveDraft() {
		dispatch('saveDraft', code)
	}

	let vimDisposable: IDisposable | undefined = $state(undefined)

	function onVimDisable() {
		vimDisposable?.dispose()
	}

	function onVimMode() {
		if (editor && statusDiv) {
			vimDisposable = initVim(editor, statusDiv, saveDraft)
		}
	}

	let svelteRegistered = false
	let vueRegistered = false
	function onFileChanges() {
		if (files && Object.keys(files).find((x) => x.endsWith('.svelte')) != undefined) {
			if (!svelteRegistered) {
				svelteRegistered = true
				languages.register({
					id: 'svelte',
					extensions: ['.svelte'],
					aliases: ['Svelte', 'svelte'],
					mimetypes: ['application/svelte']
				})
				languages.setLanguageConfiguration('svelte', htmllang.conf as any)

				languages.setMonarchTokensProvider('svelte', htmllang.language as any)
			}
		}

		if (files && Object.keys(files).find((x) => x.endsWith('.vue')) != undefined) {
			if (!vueRegistered) {
				vueRegistered = true
				languages.register({
					id: 'vue',
					extensions: ['.vue'],
					aliases: ['Vue', 'Vue'],
					mimetypes: ['application/svelte']
				})
				languages.setLanguageConfiguration('vue', conf as any)

				languages.setMonarchTokensProvider('vue', language as any)
			}
		}

		if (files && model) {
			for (const [path, { code, readonly }] of Object.entries(files)) {
				const luri = mUri.file(path)
				if (luri.toString() != model.uri.toString()) {
					let nmodel = meditor.getModel(luri)

					if (nmodel == undefined) {
						const lmodel = meditor.createModel(code, extToLang(path?.split('.')?.pop()!), luri)
						if (readonly) {
							lmodel.onDidChangeContent((evt) => {
								// This will effectively undo any new edits
								if (lmodel.getValue() != code && code) {
									lmodel.setValue(code)
								}
							})
						}
					} else {
						const lmodel = meditor.getModel(luri)
						if (lmodel && code) {
							lmodel.setValue(code)
						}
					}
				}
			}
		}
	}

	let timeoutModel: number | undefined = undefined
	/** Wall-clock start (ms) of the current debounce chain. Reset whenever
	 * the trailing fire lands — so a typing burst → pause → typing burst
	 * gets a fresh leading fire instead of inheriting the previous cap. */
	let changeChainStart: number | undefined = undefined
	async function loadMonaco() {
		setMonacoTypescriptOptions()
		console.log('path', uri)

		try {
			console.log("Loading Monaco's language client")
			await initializeVscode('editor', divEl!)
			console.log('done loading Monaco and vscode')
		} catch (e) {
			console.log('error initializing services', e)
		}
		// Unmounted while the services loaded: the container is detached, and
		// creating the editor on it throws.
		if (destroyed || !divEl?.isConnected) return

		// vscode.languages.registerDefinitionProvider('*', {
		// 	provideDefinition(document, position, token) {
		// 		// Get the word under the cursor (this will be the import or function being clicked)
		// 		const wordRange = document.getWordRangeAtPosition(position)
		// 		const word = document.getText(wordRange)

		// 		// Do something with the word (for example, log it or handle it)
		// 		console.log('Clicked on import or symbol:', word)

		// 		// Optionally, you can also return a definition location
		// 		return null // If you don't want to override the default behavior
		// 	}
		// })
		// console.log('bef ready')
		// console.log('af ready')

		initialized = true

		try {
			model = meditor.createModel(code ?? '', lang == 'nu' ? 'python' : lang, mUri.parse(uri))
		} catch (err) {
			console.log('model already existed', err)
			const nmodel = meditor.getModel(mUri.parse(uri))
			if (!nmodel) {
				throw err
			}
			model = nmodel
		}
		model.updateOptions(lang == 'python' ? { tabSize: 4, insertSpaces: true } : updateOptions)

		onFileChanges()

		try {
			editor = meditor.create(divEl as HTMLDivElement, {
				...editorConfig(
					code ?? '',
					lang,
					automaticLayout,
					fixedOverflowWidgets,
					$relativeLineNumbers
				),
				model,
				fontSize: small ? editorFontSize.small : editorFontSize.regular,
				lineNumbersMinChars,
				// overflowWidgetsDomNode: widgets,
				tabSize: lang == 'python' ? 4 : 2,
				folding,
				padding: { bottom: yPadding, top: yPadding }
			})
			if (key && editorPositionMap?.[key]) {
				editor.setPosition(editorPositionMap[key])
				editor.revealPositionInCenterIfOutsideViewport(editorPositionMap[key])
			}
		} catch (e) {
			console.error('Error loading monaco:', e)
			return
		}

		keepModelAroundToAvoidDisposalOfWorkers()

		// In VSCode webview (iframe), clipboard operations need special handling
		// because the webview has restricted clipboard API access
		if (window.parent !== window) {
			editor.addCommand(KeyMod.CtrlCmd | KeyCode.KeyC, function () {
				document.execCommand('copy')
			})
			editor.addCommand(KeyMod.CtrlCmd | KeyCode.KeyX, function () {
				document.execCommand('cut')
			})
			// Paste is scoped to this editor's container instead of a global
			// Ctrl+V keybinding, which would leak across editor instances.
			pasteCleanup?.()
			pasteCleanup = registerWebviewPaste(divEl, () => editor)
		}

		// updateEditorKeybindingsMode(editor, 'vim', undefined)

		// Raw app lint collection: listen for marker changes and report to store
		let markerChangeDisposable: IDisposable | undefined = undefined
		if (rawAppRunnableKey && model) {
			markerChangeDisposable = meditor.onDidChangeMarkers((uris) => {
				if (!model || !rawAppRunnableKey) return
				const modelUri = model.uri.toString()
				if (uris.some((u) => u.toString() === modelUri)) {
					updateRawAppLintDiagnostics()
				}
			})
			// Initial lint diagnostics collection
			updateRawAppLintDiagnostics()
		}

		let ataModel: number | undefined = undefined

		editor?.onDidChangeModelContent((event) => {
			// Leading fire on the first keystroke of a burst: every
			// downstream consumer (autosave's 1.5s debouncer, the
			// `bind:code` chain, change listeners) sees text within the
			// same tick instead of after `changeTimeout` ms of silence.
			// Subsequent keystrokes within the burst are trailing-only
			// (debounced by `changeTimeout`), with a hard ceiling at
			// `chainStart + maxChangeTimeout` so continuous typing still
			// materializes at least once per `maxChangeTimeout` window.
			const now = Date.now()
			if (changeChainStart === undefined) {
				updateCode()
				changeChainStart = now
			}
			timeoutModel && clearTimeout(timeoutModel)
			const fireAt = Math.min(now + changeTimeout, changeChainStart + maxChangeTimeout)
			timeoutModel = setTimeout(
				() => {
					updateCode()
					timeoutModel = undefined
					changeChainStart = undefined
				},
				Math.max(0, fireAt - now)
			)

			if (lang === 'python') {
				pythonVersionTimeout && clearTimeout(pythonVersionTimeout)
				pythonVersionTimeout = setTimeout(() => reloadIfPythonVersionChanged(false), 1000)
			}

			ataModel && clearTimeout(ataModel)
			ataModel = setTimeout(() => {
				if (scriptLang == 'bun' || scriptLang == 'bunnative') {
					ata?.(getCode())
				}
			}, 1000)
		})

		editor?.onDidBlurEditorText(() => {
			dispatch('blur')
		})

		editor?.onDidChangeCursorPosition((event) => {
			if (key) editorPositionMap[key] = event.position
		})

		editor?.onDidFocusEditorText(() => {
			dispatch('focus')

			// for escape we use onkeydown instead of addCommand because addCommand on escape specifically prevents default behavior (like autocomplete cancellation)
			editor?.onKeyDown((e) => {
				if (e.keyCode === KeyCode.Escape) {
					if (showInlineAIChat) {
						closeAIInlineWidget()
					}
					aiChatEditorHandler?.rejectAll()
				}
			})

			editor?.addCommand(KeyMod.CtrlCmd | KeyCode.KeyS, function () {
				updateCode()
				shouldBindKey && format && format()
				// Monaco swallows the keydown (addCommand prevents default and
				// stops propagation), so page-level Ctrl/Cmd+S handlers never
				// see it. Re-broadcast as a window event so editors that flush
				// a draft on the shortcut can react regardless of which Monaco
				// has focus. Only after `tick()`: the autosave payload is parked
				// by a `$effect`, so dispatching synchronously would make every
				// listener flush the state from before `updateCode()`.
				void tick().then(() => window.dispatchEvent(new CustomEvent('wm-monaco-save-shortcut')))
			})

			editor?.addCommand(KeyMod.CtrlCmd | KeyCode.Enter, function () {
				updateCode()
				if (!shouldBindKey || !cmdEnterAction) return
				void runCmdEnterWithDdlGuard()
			})

			editor?.addCommand(KeyMod.CtrlCmd | KeyMod.Shift | KeyCode.Digit7, function () {
				// CMD + slash (toggle comment) on some EU keyboards
				editor?.trigger('keyboard', 'editor.action.commentLine', {})
			})

			editor?.addCommand(KeyMod.CtrlCmd | KeyCode.KeyL, function () {
				// Monaco runs a command for whichever editor has focus, this one or not.
				if (editor?.hasWidgetFocus()) attachSelectionToChat()
			})

			editor?.addCommand(KeyMod.CtrlCmd | KeyCode.KeyK, function () {
				if (!editor?.hasWidgetFocus()) return
				if (newSessionSource) {
					showInlineAIChat = !showInlineAIChat
				} else {
					attachSelectionToChat()
				}
			})

			editor?.addCommand(KeyMod.CtrlCmd | KeyCode.KeyU, function () {
				dispatch('toggleTestPanel')
			})

			if (
				!websocketAlive.pyright &&
				!websocketAlive.ruff &&
				!websocketAlive.shellcheck &&
				!websocketAlive.go &&
				!websocketInterval
			) {
				reloadWebsocket()
			}
		})

		reloadWebsocket()

		setTypescriptExtraLibs()
		setTypescriptRTNamespace()
		return () => {
			console.log('disposing editor')
			ata = undefined
			try {
				closeWebsockets()
				vimDisposable?.dispose()
				closeAIInlineWidget()
				markerChangeDisposable?.dispose()
				// Note: We don't clear lint diagnostics on dispose - they persist across runnable switches
				// Diagnostics are only updated when Monaco reports new markers for this runnable
				console.log('disposing editor')
				model?.dispose()
				editor && editor.dispose()
				console.log('disposed editor')
			} catch (err) {
				console.log('error disposing editor', err)
			}
		}
	}

	export async function fetchPackageDeps(deps: DepsToGet) {
		ata?.(deps)
	}

	let customTsTypesData = resource([() => lang], async () => {
		if (lang !== 'typescript') return undefined
		let datatables = (
			await WorkspaceService.listDataTables({ workspace: $operatingWorkspace ?? '' })
		).map((d) => d.name)
		let ducklakes = await WorkspaceService.listDucklakes({ workspace: $operatingWorkspace ?? '' })
		return { datatables, ducklakes }
	})
	function setTypescriptCustomTypes() {
		if (!customTsTypesData.current) return
		if (lang !== 'typescript') return

		const ducklakeNames = customTsTypesData.current.ducklakes
		const datatableNames = customTsTypesData.current.datatables

		const ducklakeNameType = ducklakeNames.length
			? ducklakeNames.map((name) => JSON.stringify(name)).join(' | ')
			: 'string'
		const datatableNameType = datatableNames.length
			? datatableNames.map((name) => JSON.stringify(name)).join(' | ')
			: 'string'
		const isDucklakeOptional = ducklakeNames.includes('main')
		const isDataTableOptional = datatableNames.includes('main')

		const libs = extraLibSession()
		libs.add(
			`export {};
			declare module 'windmill-client' {
				import { type DatatableSqlTemplateFunction, type SqlTemplateFunction } from 'windmill-client';
				export function ducklake(name${isDucklakeOptional ? '?' : ''}: ${ducklakeNameType}): SqlTemplateFunction;
				export function datatable(name${isDataTableOptional ? '?' : ''}: ${datatableNameType}): DatatableSqlTemplateFunction;
			}`,
			workspaceSdkPath(scriptLang)
		)
		return libs.release
	}

	async function setTypescriptRTNamespace() {
		if (
			scriptLang &&
			(scriptLang === 'bun' ||
				scriptLang === 'deno' ||
				scriptLang === 'bunnative' ||
				scriptLang === 'nativets')
		) {
			// The generated client resolves `undefined` for any response whose body it
			// cannot read — `getResponseBody` swallows a parse failure and returns
			// nothing, which `catchErrorCodes` passes through on a 2xx. Typing says
			// otherwise, so without this the editor dies on mount rather than losing
			// its resource-type autocomplete.
			const resourceTypes =
				(await ResourceService.listResourceType({
					workspace: $operatingWorkspace ?? ''
				})) ?? []

			const namespace = formatResourceTypes(
				resourceTypes,
				scriptLang === 'bunnative' ? 'bun' : scriptLang
			)

			typescriptDefaults.addExtraLib(namespace, 'rt.d.ts')
		}
	}

	async function setTypescriptExtraLibs() {
		if (extraLib) {
			const uri = mUri.parse('file:///extraLib.d.ts')
			typescriptDefaults.addExtraLib(extraLib, uri.toString())
		}

		if (
			lang === 'typescript' &&
			(scriptLang == 'bun' || scriptLang == 'tsx' || scriptLang == 'bunnative') &&
			ata == undefined
		) {
			absolutePathExtraLibs.forEach((d) => d.dispose())
			absolutePathExtraLibs.clear()
			const hostname = getHostname()
			ataLibs.release()
			const libs = extraLibSession()
			ataLibs = libs
			const project = projectRoot(scriptLang)

			const addLibraryToRuntime = async (code: string, _path: string) => {
				if (libs.signal.aborted) return
				const path = project + _path
				let uri = mUri.parse(path)
				console.log('adding library to runtime', path)
				libs.add(code, path)
				try {
					await vscode.workspace.fs.writeFile(uri, new TextEncoder().encode(code))
				} catch (e) {
					console.log('error writing file', e)
				}
			}

			const addLocalFile = async (code: string, _path: string) => {
				if (libs.signal.aborted) return
				let p = new URL(_path, uri).href
				let nuri = mUri.parse(p)
				console.log('adding local file', _path, nuri.toString())
				// Monaco's TS service resolves relative imports against the importer's URI (finding the
				// model), but absolute paths like "/u/admin/foo" are looked up as raw paths and miss the
				// `file://` model. Register them as extra libs so TS can resolve them.
				if (_path.startsWith('/')) {
					absolutePathExtraLibs.get(_path)?.dispose()
					absolutePathExtraLibs.set(_path, typescriptDefaults.addExtraLib(code, _path))
				}
				if (editor) {
					let localModel = meditor.getModel(nuri)
					if (localModel) {
						localModel.setValue(code)
					} else {
						meditor.createModel(code, 'typescript', nuri)
					}
					try {
						if (model) {
							model?.setValue(model.getValue())
						}
					} catch (e) {
						console.log('error resetting model', e)
					}
				}
			}
			await initWasmTs()
			const root = await genRoot(hostname)
			if (destroyed || libs.signal.aborted) return
			console.log('SETUP TYPE ACQUISITION', { root, path })
			ata = setupTypeAcquisition({
				projectName: 'Windmill',
				signal: libs.signal,
				depsParser: (c) => {
					return parseTypescriptDeps(c)
				},
				root,
				scriptPath: path,
				logger: console,
				delegate: {
					receivedFile: addLibraryToRuntime,
					localFile: addLocalFile,
					progress: (downloaded: number, total: number) => {
						// console.log({ dl, ttl })
					},
					started: () => {
						console.log('ATA start')
					},
					finished: (f) => {
						console.log('ATA done')
					}
				}
			})
			if (scriptLang == 'bun') {
				ata('import "bun-types"')
			}
			if (scriptLang == 'bunnative' || scriptLang == 'bun') {
				ata(code ?? '')
			}
			dispatch('ataReady')
		}
	}

	export function addAction(
		id: string,
		label: string,
		callback: (editor: meditor.IStandaloneCodeEditor) => void,
		keybindings: number[] = []
	) {
		editor?.addAction({
			id,
			label,
			keybindings,
			contextMenuGroupId: 'navigation',
			run: function (editor: meditor.IStandaloneCodeEditor) {
				callback(editor)
			}
		})
	}

	function closeAIInlineWidget() {
		showInlineAIChat = false
	}

	$effect(() => {
		const fontSize = small ? editorFontSize.small : editorFontSize.regular
		if (editor) {
			editor.updateOptions({ fontSize })
		}
	})

	let loadTimeout: number | undefined = undefined
	onMount(async () => {
		if (BROWSER) {
			if (loadAsync) {
				loadTimeout = setTimeout(() => loadMonaco().then((x) => (disposeMethod = x)), 0)
			} else {
				let m = await loadMonaco()
				disposeMethod = m
			}
		}
	})

	onDestroy(() => {
		// Flush a pending keystroke debounce, or unmounting discards the last
		// `changeTimeout` ms of typing. Both guards are load-bearing: without a pending
		// timer Monaco isn't the newer side (an external write may be), and before init
		// `getCode()` is '' — flushing either case overwrites real content.
		if (editor && timeoutModel !== undefined) {
			updateCode()
		}
		valueAfterDispose = getCode()
		pasteCleanup?.()
		destroyed = true
		disposeMethod && disposeMethod()
		websocketInterval && clearInterval(websocketInterval)
		sqlSchemaCompletor && sqlSchemaCompletor.dispose()
		autocompletor && autocompletor.dispose()
		sqlTypeCompletor && sqlTypeCompletor.dispose()
		resultCollectionCompletor && resultCollectionCompletor.dispose()
		workspaceMacroCompletor && workspaceMacroCompletor.dispose()
		schemaContractCompletor && schemaContractCompletor.dispose()
		preprocessorCompletor && preprocessorCompletor.dispose()
		timeoutModel && clearTimeout(timeoutModel)
		changeChainStart = undefined
		loadTimeout && clearTimeout(loadTimeout)
		pythonVersionTimeout && clearTimeout(pythonVersionTimeout)
		aiChatEditorHandler?.clear()
		absolutePathExtraLibs.forEach((d) => d.dispose())
		absolutePathExtraLibs.clear()
		ataLibs.release()
	})

	async function genRoot(hostname: string) {
		const workspace = $operatingWorkspace ?? ''
		const cached = $lspTokenStore
		let token = cached?.workspace === workspace ? cached.token : undefined
		if (!token) {
			let expiration = new Date()
			expiration.setHours(expiration.getHours() + 72)
			const newToken = await UserService.createToken({
				requestBody: {
					label: 'Ephemeral lsp token',
					expiration: expiration.toISOString(),
					workspace_id: workspace || undefined,
					// It reads the scripts an import names as the editing user would, admin included.
					admin: true,
					super_admin: needsSuperAdminFor(workspace)
				}
			})
			$lspTokenStore = { workspace, token: newToken }
			token = newToken
		}
		let root = hostname + '/api/scripts_u/tokened_raw/' + $operatingWorkspace + '/' + token
		return root
	}

	function acceptCodeChanges() {
		const mode = aiChatEditorHandler?.getReviewMode?.()
		if (mode === 'revert') {
			aiChatEditorHandler?.keepAll()
		} else {
			aiChatEditorHandler?.acceptAll()
		}
	}

	function rejectCodeChanges() {
		const mode = aiChatEditorHandler?.getReviewMode?.()
		if (mode === 'revert') {
			aiChatEditorHandler?.revertAll()
		} else {
			aiChatEditorHandler?.rejectAll()
		}
	}

	function onKeyDown(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			if (showInlineAIChat) {
				closeAIInlineWidget()
			}
			rejectCodeChanges()
		} else if ((e.ctrlKey || e.metaKey) && e.key === 'ArrowDown' && aiChatManager.pendingNewCode) {
			acceptCodeChanges()
		}
	}
	$effect(() => {
		lang = scriptLangToEditorLang(scriptLang)
	})

	$effect(() => {
		filePath = computePath(path)
	})
	$effect(() => {
		path != initialPath &&
			(scriptLang == 'deno' || scriptLang == 'bun' || scriptLang == 'bunnative') &&
			untrack(() => {
				handlePathChange()
			})
	})
	$effect(() => {
		initialized && lang === 'sql' && scriptLang
			? untrack(() => addSqlTypeCompletions())
			: (sqlTypeCompletor?.dispose(), resultCollectionCompletor?.dispose())
	})

	$effect(() => {
		initialized && lang === 'sql' && scriptLang === 'duckdb'
			? untrack(() => {
					addWorkspaceMacroCompletions()
				})
			: workspaceMacroCompletor?.dispose()
	})

	// Pipeline annotation grammar is language-agnostic (`//` / `--` / `#`
	// comment headers), so contract-ref completions register for every script
	// language that can be a pipeline member. The provider line-gates itself,
	// so it is inert outside annotation lines.
	$effect(() => {
		initialized && ['duckdb', 'python3', 'bun', 'deno', 'nativets'].includes(scriptLang ?? '')
			? untrack(() => addSchemaContractCompletions())
			: schemaContractCompletor?.dispose()
	})

	// Schema-contract markers arrive as a prop because the mirror can finish
	// computing before Monaco initializes on mount — reacting to `initialized`
	// re-applies the pending set once the model exists. The ever-set latch
	// keeps unrelated editors from calling setModelMarkers with [] forever.
	let contractMarkersEverSet = false
	$effect(() => {
		const ms = schemaContractMarkers
		if (!initialized || (ms.length === 0 && !contractMarkersEverSet)) return
		contractMarkersEverSet = true
		untrack(() => {
			const model = editor?.getModel()
			if (!model) return
			meditor.setModelMarkers(
				model,
				'schema-contracts',
				ms.map((m) => ({ ...m, severity: MarkerSeverity.Warning }))
			)
		})
	})

	$effect(() => {
		initialized && canHavePreprocessor(lang) && enablePreprocessorSnippet
			? untrack(() => addPreprocessorCompletions(lang))
			: preprocessorCompletor?.dispose()
	})

	let lastArg = undefined
	$effect(() => {
		let newArg = lang === 'graphql' ? args?.api : args?.database
		if (newArg !== lastArg) {
			lastArg = newArg
			$dbSchemas && untrack(() => updateSchema(newArg))
		}
	})
	$effect(() => {
		console.log('updating db schema completions', dbSchema, lang)
		initialized &&
			dbSchema &&
			['sql', 'graphql'].includes(lang) &&
			untrack(() => addDBSchemaCompletions())
	})
	$effect(() => {
		;(!dbSchema || lang !== 'sql') && untrack(() => disposeSqlSchemaCompletor())
	})
	$effect(() => {
		;(!dbSchema || lang !== 'graphql') && untrack(() => disposeGaphqlService())
	})
	$effect(() => {
		const currentWorkflowAsCode = workflowAsCode
		completionInfo?.enabled &&
			$codeCompletionSessionEnabled &&
			Autocompletor.isProviderModelSupported(completionInfo.codeCompletionModel) &&
			initialized &&
			editor &&
			scriptLang &&
			untrack(() => editor && addAutoCompletor(editor, scriptLang, currentWorkflowAsCode))
	})
	$effect(() => {
		$copilotInfo.enabled && initialized && editor && untrack(() => editor && addChatHandler(editor))
	})
	$effect(() => {
		;(!$codeCompletionSessionEnabled || !completionInfo?.enabled) && autocompletor?.dispose()
	})
	$effect(() => {
		if (yContent && awareness && model && editor) {
			untrack(() => {
				monacoBinding && monacoBinding.destroy()
				monacoBinding = new MonacoBinding(
					yContent,
					model!,
					new Set([editor as meditor.IStandaloneCodeEditor]),
					awareness
				)
			})
		}
	})
	$effect(() => {
		editor && $vimMode && statusDiv && untrack(() => onVimMode())
	})
	$effect(() => {
		!$vimMode && vimDisposable && untrack(() => onVimDisable())
	})
	$effect(() => {
		files && model && untrack(() => onFileChanges())
	})
	$effect(() => {
		editor?.updateOptions({
			lineNumbers: $relativeLineNumbers ? 'relative' : 'on'
		})
	})

	let applyExternalCode = useDebounce(() => alignCodeWithEditor(true), 800)

	// Last `code` value the editor itself produced or aligned to. Used to tell an
	// echo (the bindable changed because the user typed — Monaco is already
	// ahead) from a genuine external write. Without this, a typing burst longer
	// than the debounce window would sync the lagging `code` back over newer
	// keystrokes. Must be kept in step with every editor↔`code` sync point.
	let lastEditorCode = code

	function alignCodeWithEditor(history: boolean) {
		const ed = editor
		if (!ed) return
		const next = code ?? ''
		const value = ed.getValue()
		const model = ed.getModel()
		// Some keystrokes are still being debounced, don't overwrite them.
		// When the debounce is done, updateCode will be called and the code will be aligned with the editor.
		if (timeoutModel !== undefined) return
		if (!model) return
		lastEditorCode = next
		if (value === next) return
		if (history) {
			ed.pushUndoStop()
			ed.executeEdits('external', [{ range: model.getFullModelRange(), text: next }])
			ed.pushUndoStop()
		} else {
			ed.setValue(next)
		}
		// The write above went through `onDidChangeModelContent`, which arms the
		// keystroke debounce as if the user had typed. Monaco now holds exactly
		// `code`, so there is nothing to flush — and leaving the timer armed makes
		// every "is Monaco the newer side?" check (notably the unmount flush) answer
		// yes on the strength of our own write.
		cancelPendingChanges()
	}

	// External `code` prop changes should flow into the Monaco editor. Skip
	// echoes: when `code` matches what the editor last produced (`updateCode`)
	// or aligned to, the change came from the editor itself, so syncing back
	// would clobber input typed since. Only genuine external writes — where
	// `code` diverges from `lastEditorCode` — schedule a sync. The `untrack`
	// block reads/writes Monaco without subscribing, so we don't loop.
	$effect(() => {
		;[code, editor]
		if (!editor) return
		untrack(() => {
			if (code === lastEditorCode) return
			applyExternalCode()
		})
	})
	let isTsWorkerInitialized = resource([() => lang, () => initialized], async () => {
		if (lang !== 'typescript' || !initialized) return false
		// Use the stable model URI (computed once at mount), not filePath which changes on rename
		await waitForWorkerInitialization(uri)
		return true
	})

	// Update SQL query type information in the TypeScript worker
	// This enables TypeScript to show proper types for SQL template literals
	let handleSqlTypingInTs = useDebounce(function handleSqlTypingInTs() {
		if (lang !== 'typescript' || !isTsWorkerInitialized.current) return
		if (!preparedAssetsSqlQueries || preparedAssetsSqlQueries.length === 0) {
			// Clear SQL queries if none exist
			updateSqlQueriesInWorker(uri, [])
			return
		}

		// Send SQL query information to the custom TypeScript worker
		// The worker will inject type parameters into the code that TypeScript analyzes

		// Worker async function call freezes if we pass a Proxy, $state.snapshot() is very important here
		// Filter out queries with raw interpolations — they can't be type-checked
		let queriesToSend = $state
			.snapshot(preparedAssetsSqlQueries)
			.filter((q) => !q.has_raw_interpolation)
		updateSqlQueriesInWorker(uri, queriesToSend)
	}, 250)

	watch([() => preparedAssetsSqlQueries, () => lang, () => isTsWorkerInitialized.current], () => {
		handleSqlTypingInTs()
	})

	watch([() => customTsTypesData.current], setTypescriptCustomTypes)
</script>

<HostWindow onkeydown={onKeyDown} />
<!-- The instance Python version may have changed in another tab meanwhile. -->
<svelte:document
	onvisibilitychange={() =>
		document.visibilityState === 'visible' && reloadIfPythonVersionChanged(true)}
/>
<EditorTheme />
{#if datatableForMigrations && $operatingWorkspace}
	<DdlMigrationGuard
		bind:this={ddlGuard}
		workspace={$operatingWorkspace}
		datatable={datatableForMigrations}
	/>
{/if}
{#if !editor}
	<div class="inset-0 absolute overflow-clip">
		<FakeMonacoPlaceHolder {code} lineNumbersWidth={51} />
	</div>
{/if}
<div bind:this={divEl} class="{clazz} editor {disabled ? 'disabled' : ''}"></div>
{#if $vimMode}
	<div class="fixed bottom-0 z-30" bind:this={statusDiv}></div>
{/if}

{#if $reviewingChanges}
	<GlobalReviewButtons onAcceptAll={acceptCodeChanges} onRejectAll={rejectCodeChanges} />
{/if}

{#if editor && showInlineAIChat && newSessionSource}
	<AIChatInlineWidget
		{editor}
		line={editor.getSelection()?.startLineNumber ?? 1}
		onSend={sendInlinePrompt}
		onClose={(refocus) => {
			closeAIInlineWidget()
			if (refocus) editor?.focus()
		}}
	/>
{/if}

<style global lang="postcss">
	.editor {
		@apply p-0;
	}
	.yRemoteSelection {
		background-color: rgb(250, 129, 0, 0.5);
	}
	.yRemoteSelectionHead {
		position: absolute;
		border-left: orange solid 2px;
		border-top: orange solid 2px;
		border-bottom: orange solid 2px;
		height: 100%;
		box-sizing: border-box;
	}
	.yRemoteSelectionHead::after {
		position: absolute;
		content: ' ';
		border: 3px solid orange;
		border-radius: 4px;
		left: -4px;
		top: -5px;
	}
</style>
