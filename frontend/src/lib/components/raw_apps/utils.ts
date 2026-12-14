import type { ScriptLang, ScriptModule } from '../../gen/types.gen'
import type { Schema } from '../../common'
import { schemaToTsType } from '../../schema'
import { isRunnableByName, isRunnableByPath, type RunnableWithFields } from '../apps/inputType'
import type { InlineScript } from '../apps/sharedTypes'
import { stateSnapshot } from '$lib/stateSnapshot.svelte'
import { appSourceToDraftValue, normalizeRawAppData } from './rawAppDraftValue'
import { urlParamsToObject } from '$lib/utils/queryParams'
import {
	applyEdits as applyJsoncEdits,
	findNodeAtLocation as findJsoncNode,
	modify as modifyJsonc,
	parse as parseJsonc,
	parseTree as parseJsoncTree,
	type ParseError
} from 'jsonc-parser'
import { apiPath } from '$lib/apiPathParams'

// export type RunnableWithFields = any

type RunnableWithInlineScript = RunnableWithFields & {
	inlineScript?: InlineScript & { language: ScriptLang }
	viewer_data_access?: boolean
}
export type Runnable = RunnableWithInlineScript | undefined

export type RawApp = {
	files: string[]
}

function moduleExtension(language: ScriptLang | undefined): string | undefined {
	if (language === 'bun' || language === 'bunnative') return 'ts'
	if (language === 'python3') return 'py'
	return undefined
}

/** Ids of the sibling runnables `content` imports as `./<id>` (TS) or `.<id>` (Python). */
function siblingImports(content: string, ext: string): string[] {
	const pattern =
		ext === 'ts'
			? /(?:from|import)\s*['"]\.\/([^'"/]+?)(?:\.ts)?['"]/g
			: /^\s*from\s+\.([A-Za-z_]\w*)\s+import\b/gm
	return Array.from(content.matchAll(pattern), (m) => m[1])
}

/**
 * The app's other inline runnables that runnable `id` imports, directly or through one
 * another, as the modules its preview ships with so those imports resolve to the
 * editor's code. Deploy stores the same set on the runnable.
 */
export function rawAppPreviewModules(
	runnables: Record<string, Runnable>,
	id: string
): Record<string, ScriptModule> | undefined {
	const own = runnables[id]?.inlineScript
	const ext = moduleExtension(own?.language)
	if (!own || !ext) return undefined
	const modules: Record<string, ScriptModule> = {}
	const queue = siblingImports(own.content, ext)
	while (queue.length > 0) {
		const siblingId = queue.pop()!
		const key = `${siblingId}.${ext}`
		const inlineScript = runnables[siblingId]?.inlineScript
		// `main.ts` is the Bun entrypoint's own file, so no module may take that name. The
		// runnable itself is kept when a cycle reaches it: the entrypoint is not under its id.
		if (key in modules || key === 'main.ts') continue
		if (!inlineScript || moduleExtension(inlineScript.language) !== ext) continue
		modules[key] = { content: inlineScript.content, language: inlineScript.language }
		queue.push(...siblingImports(inlineScript.content, ext))
	}
	return Object.keys(modules).length > 0 ? modules : undefined
}

// Server-managed columns the deployed app row (getAppByPath) carries but the
// editor's current value never does — leaving them in renders as spurious diff.
const RAW_APP_DEPLOYED_METADATA_KEYS = [
	'raw_app',
	'id',
	'created_at',
	'created_by',
	'versions',
	'extra_perms',
	'is_draft'
] as const

/**
 * Normalize a raw-app value before a deployed-vs-current diff (or unsaved-change
 * comparison). Three sources of spurious post-deploy diff:
 *  - the deployed row carries server-managed columns (`raw_app`, timestamps, …)
 *    that the editor's current value lacks;
 *  - inline-script `lock`s are recomputed server-side at every deploy and the
 *    editor clears them on edit, so the editor value and the freshly deployed
 *    one always diverge on `lock` even though the user changed nothing there;
 *  - the deployed value omits an empty `data` while the editor always carries
 *    the default `{ tables: [] }`, so even an untouched app reads as changed.
 * All three must be neutralized symmetrically on both sides. Returns a deep
 * clone; never mutates the input (the current side is live editor state).
 */
export function stripRawAppDiffNoise<T extends Record<string, any>>(value: T): T {
	const cloned = structuredClone(stateSnapshot(value)) as Record<string, any>
	for (const key of RAW_APP_DEPLOYED_METADATA_KEYS) {
		delete cloned[key]
	}
	// Runnables/data live under `.value` on a deployed row and on the editor's
	// diff value alike, but a flat draft shape carries them top-level.
	const source = cloned.value ?? cloned
	const runnables = source.runnables
	if (runnables && typeof runnables === 'object') {
		for (const k of Object.keys(runnables)) {
			const inlineScript = runnables[k]?.inlineScript
			if (inlineScript && inlineScript.lock != undefined) {
				inlineScript.lock = undefined
			}
		}
	}
	// Canonicalize `data` so an absent and a default-empty `data` compare equal.
	source.data = normalizeRawAppData(source)
	return cloned as T
}

/**
 * Canonical raw-app value for diffing a *draft* against a *deployed* row. On top
 * of the noise stripped by stripRawAppDiffNoise, the two also differ in shape: a
 * deployed row nests its source under `value`, whereas a draft carries
 * `files`/`runnables`/`data` at the top level. `appSourceToDraftValue` collapses
 * both onto the same flat field set first. Use this for the session/compare
 * draft diff so it matches the editor's Diff button (which shares
 * stripRawAppDiffNoise).
 */
export function canonicalRawAppDiffValue(source: Record<string, any>) {
	return stripRawAppDiffNoise(appSourceToDraftValue(source))
}

/** A boolean editor-layout preference (file sidebar, split with preview), owned and
 * typically persisted by whoever passes it. */
export type LayoutFlag = { val: boolean }

export type RawAppRuntimeLogLevel = 'log' | 'info' | 'warn' | 'error' | 'debug'
export type RawAppRuntimeLogEntry = {
	level: RawAppRuntimeLogLevel
	message: string
	ts: number
}
export type RawAppPreviewLogs = {
	/** Console output of the rendered app; undefined when the preview document isn't loaded. */
	entries: RawAppRuntimeLogEntry[] | undefined
	/** Set while the latest UI Builder build failed. A failed build never reaches the preview
	 * document, so its console cannot report it. */
	buildError: string | undefined
	/** Files were sent to the UI Builder and its build has not reported back in time. */
	buildPending: boolean
	buildLogs: string
	/** The app is held back until the user answers its SDK permission prompt, so it is not running. */
	sdkConsentPending: boolean
}
export type RawAppRuntimeLogRequester = (limit: number) => Promise<RawAppPreviewLogs>

export const RAW_APP_BUILD_WAIT_MS = 20_000

/** Whether files sent to the UI Builder have produced a build result yet, so a read made
 * right after an edit waits for that edit's build instead of reporting the previous one.
 * The UI Builder carries no build id: when edits land while a build runs, the result of
 * the older build can settle the wait. */
export function createRawAppBuildTracker(timeoutMs = RAW_APP_BUILD_WAIT_MS) {
	// Stays set after a timed-out wait: the UI Builder never builds an app with no
	// entrypoint, so a build may never report, and a later read must not call it done.
	let pending = false
	let generation = 0
	let waiters: (() => void)[] = []
	function release() {
		const toRelease = waiters
		waiters = []
		toRelease.forEach((w) => w())
	}
	return {
		get pending() {
			return pending
		},
		/** Files were sent for a build; returns the generation to pass to `settle`. */
		start(): number {
			pending = true
			return ++generation
		},
		/** A build reported. With `gen`, only settles if no edit was sent since. */
		settle(gen?: number) {
			if (gen !== undefined && gen !== generation) return
			pending = false
			release()
		},
		/** Ends every wait without settling, e.g. when the editor unmounts. */
		release,
		get generation() {
			return generation
		},
		wait(): Promise<void> {
			if (!pending) return Promise.resolve()
			return new Promise((resolve) => {
				const done = () => {
					clearTimeout(timer)
					resolve()
				}
				const timer = setTimeout(() => {
					waiters = waiters.filter((w) => w !== done)
					resolve()
				}, timeoutMs)
				waiters.push(done)
			})
		}
	}
}

const RAW_APP_RUNTIME_LOG_LEVELS = new Set<RawAppRuntimeLogLevel>([
	'log',
	'info',
	'warn',
	'error',
	'debug'
])

function isRawAppRuntimeLogLevel(level: unknown): level is RawAppRuntimeLogLevel {
	return typeof level === 'string' && RAW_APP_RUNTIME_LOG_LEVELS.has(level as RawAppRuntimeLogLevel)
}

function isValidRuntimeLogTimestamp(ts: unknown): ts is number {
	return typeof ts === 'number' && Number.isFinite(ts) && !Number.isNaN(new Date(ts).getTime())
}

export function normalizeRawAppRuntimeLogs(logs: unknown): RawAppRuntimeLogEntry[] {
	if (!Array.isArray(logs)) return []
	return logs.flatMap((entry) => {
		if (!entry || typeof entry !== 'object') return []
		const { level, message, ts } = entry as Record<string, unknown>
		if (
			!isRawAppRuntimeLogLevel(level) ||
			typeof message !== 'string' ||
			!isValidRuntimeLogTimestamp(ts)
		)
			return []
		return [{ level, message, ts }]
	})
}

export function formatRuntimeLogsForChat(entries: RawAppRuntimeLogEntry[]): string {
	const lines = entries.map((e) => {
		const date = new Date(e.ts)
		const time = Number.isNaN(date.getTime()) ? '--:--:--' : date.toISOString().slice(11, 23)
		return `[${time}] ${e.level.toUpperCase()}: ${e.message}`
	})
	return lines.join('\n')
}

const BUILD_LOG_TAIL_LINES = 40
const BUILD_LOG_TAIL_CHARS = 6000
// Per-package install progress: dozens of lines per build that would crowd the errors out of the tail.
const ROUTINE_INSTALL_LOG_LINE =
	/^\s*(Using cached resolution|Using idb cache|Resolved \S+@|Extract(ing|ed) )/

export function formatBuildLogTailForChat(buildLogs: string): string {
	// The bundler log accumulates every install and build since the editor opened.
	const lines = buildLogs
		.split('\n')
		.filter((line) => line.trim() && !ROUTINE_INSTALL_LOG_LINE.test(line))
		.slice(-BUILD_LOG_TAIL_LINES)
	let tail = lines.join('\n')
	while (tail.length > BUILD_LOG_TAIL_CHARS && lines.length > 1) {
		lines.shift()
		tail = lines.join('\n')
	}
	tail = tail.slice(-BUILD_LOG_TAIL_CHARS)
	return tail ? `Recent bundler logs:\n${tail}` : 'No bundler logs yet.'
}

export function formatBuildFailureForChat(buildError: string, buildLogs: string): string {
	return [
		'The app build FAILED, so the preview is not running the current code. Fix these errors in the frontend files, then call get_app_runtime_logs again to confirm the build passes.',
		`Build error:\n${buildError}`,
		formatBuildLogTailForChat(buildLogs)
	].join('\n\n')
}

export type RawAppRunSummary = {
	job_id: string
	component: string
	status: 'running' | 'completed'
	created_at?: number
	started_at?: number
	duration_ms?: number
}
export type RawAppRunsProvider = () => RawAppRunSummary[] | undefined

/** What to capture, in the preview page's CSS px; the visible viewport when empty. */
export type RawAppScreenshotTarget = {
	selector?: string
	/** [x0, y0, x1, y1] from the top-left of the whole page. */
	region?: [number, number, number, number]
	fullPage?: boolean
}

export type CssRect = { x: number; y: number; width: number; height: number }

export type RawAppScreenshot = {
	dataUrl: string
	/** The page area the image shows, clamped to the page. */
	rect?: CssRect
	/** The whole scrollable page's size. */
	page?: { width: number; height: number }
	/** Image px per CSS px, before any later downscale. */
	scale?: number
	/** Elements the selector matched; the first one is captured. */
	matchCount?: number
}

/** Capture the live raw-app preview as a PNG. Rejects when the preview isn't
 * ready. Registered by the editor, dispatched by the session runtime for the
 * global `take_screenshot` tool. */
export type RawAppScreenshotRequester = (
	target?: RawAppScreenshotTarget
) => Promise<RawAppScreenshot>

export function formatAppRunsForChat(runs: RawAppRunSummary[]): string {
	return JSON.stringify(runs, null, 2)
}

/** `sandbox` attribute of a sandbox-isolated app's frame, deployed or in the editor preview. */
export const RAW_APP_SANDBOX_FLAGS =
	'allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals allow-top-navigation'

/** Envelope type for a sandboxed pop-out's relayed messages. */
export const RAW_APP_PREVIEW_RELAY = 'wm:previewRelay'

/** Where a sandboxed app's (shimmed) localStorage persists, per app. The editor
 * preview has its own store, so testing in it never touches the deployed app's data. */
export function rawAppStorageKey(workspace: string, path: string, preview = false): string {
	return `wm_apps_localstorage:${preview ? 'p:' : ''}${workspace}:${path}`
}

export function readRawAppStorage(storeKey: string): Record<string, string> {
	try {
		return JSON.parse(localStorage.getItem(storeKey) || '{}')
	} catch (_) {
		return {}
	}
}

/** Applies one `wm_ls_op` relayed by a sandboxed app's storage shim. */
export function applyRawAppStorageOp(storeKey: string, d: any) {
	try {
		const s = readRawAppStorage(storeKey)
		if (d.op === 'set') s[d.key] = String(d.value)
		else if (d.op === 'remove') delete s[d.key]
		else if (d.op === 'clear') for (const k in s) delete s[k]
		localStorage.setItem(storeKey, JSON.stringify(s))
	} catch (_) {}
}

/** A full-code app's `window.ctx`, on every path that runs one. `query` is the viewer
 * page's, built as a low-code app's `ctx.query`, and `{}` rather than absent. */
export function rawAppCtx(
	user: unknown,
	workspace: string | undefined,
	path: string,
	search: string
) {
	return {
		ctx: user,
		workspace,
		path,
		query: urlParamsToObject(new URLSearchParams(search), { stripReserved: true })
	}
}

// The sandboxed (isolated) raw-app wrapper is generated server-side and served as
// a sandboxed, opaque-origin document (see `get_raw_app_data` in the backend
// `apps.rs`, WIN-2006) — a blob: URL cannot carry the `CSP: sandbox` response
// header that enforces isolation, so the wrapper must come from the backend.
//
// The function below is used ONLY for the unsandboxed path (the default — the
// publisher did not opt into sandbox isolation). It is loaded as a blob: URL —
// same-origin with the SPA — so, with `allow-same-origin`, the bundle runs with
// the viewer's full session. Crucially this is an in-memory blob, not a
// real-origin endpoint, so it is not a URL an attacker can navigate a logged-in
// victim to in order to gain isolation-bypassing access — the backend `.html`
// document stays sandboxed whenever the publisher did opt in.
export function unsandboxedRawAppHtml(
	workspace: string,
	secret: string,
	ctx: any,
	baseUrl: string,
	initialHash: string
) {
	const bundleUrl = baseUrl + apiPath`/api/w/${workspace}/apps_u/get_data/v/${secret}`
	return `<!DOCTYPE html>
<html>
<head>
	<meta charset="UTF-8" />
	<!-- Before the app's own stylesheet, so a bundle that wants a margin can still set one: the
	     browser default of 8px would otherwise frame every app with a gap it never asked for. -->
	<style>html, body { margin: 0; }</style>
	<link rel="stylesheet" href="${bundleUrl}.css" />
	<script>
		window.ctx = ${ctx ? JSON.stringify(ctx).replace(/</g, '\\u003c') : 'undefined'};
		(function () {
			// Keep the parent URL hash in sync for shareable URLs.
			function notifyParent() {
				try {
					if (window.parent !== window) {
						window.parent.postMessage({ type: 'windmill:hashchange', hash: window.location.hash }, '*');
					}
				} catch (_) {}
			}
			var initialHash = ${JSON.stringify(initialHash).replace(/</g, '\\u003c')};
			if (initialHash && initialHash !== '#' && !window.location.hash) {
				try { history.replaceState(null, '', initialHash); } catch (_) {}
			}
			window.addEventListener('hashchange', notifyParent);
			var _ps = history.pushState, _rs = history.replaceState;
			history.pushState = function () { _ps.apply(this, arguments); notifyParent(); };
			history.replaceState = function () { _rs.apply(this, arguments); notifyParent(); };
			setTimeout(notifyParent, 0);

			// The parent shows the app's document.title in its tab. This document has no
			// <title> of its own: document.title reads the first one, so a placeholder would
			// shadow the one a framework (React 19, react-helmet) appends.
			var lastTitle = '';
			new MutationObserver(function () {
				var t = document.title;
				if (t === lastTitle) return;
				lastTitle = t;
				try {
					if (window.parent !== window) {
						window.parent.postMessage({ type: 'windmill:title', title: t }, '*');
					}
				} catch (_) {}
			}).observe(document.head, { childList: true, subtree: true, characterData: true });
		})();
	</script>
</head>
<body>
	<div id="root"></div>
	<script src="${bundleUrl}.js"></script>
</body>
</html>`
}

// The app fills static and ctx fields itself, so the frontend never passes them.
function removeServerFilledFields(
	schema: Schema,
	fields: Record<string, { type: string }>
): Schema {
	const staticFields = Object.keys(fields).filter(
		(k) => fields[k].type == 'static' || fields[k].type == 'ctx'
	)
	return {
		...schema,
		properties: {
			...Object.fromEntries(
				Object.entries(schema.properties ?? {}).filter(([k]) => !staticFields.includes(k))
			)
		}
	}
}

function hiddenRunnableToTsType(runnable: Runnable) {
	if (isRunnableByName(runnable)) {
		if (runnable?.inlineScript?.schema) {
			return schemaToTsType(
				removeServerFilledFields(runnable?.inlineScript?.schema, runnable?.fields ?? {})
			)
		} else {
			return '{}'
		}
	} else if (isRunnableByPath(runnable)) {
		if (runnable?.schema) {
			return schemaToTsType(
				removeServerFilledFields(runnable.schema as Schema, runnable?.fields ?? {})
			)
		} else {
			return '{}'
		}
	} else {
		return '{}'
	}
}

function isNodeModulesPath(path: string): boolean {
	return path
		.replace(/^(\.?\/)+/, '')
		.split(/[/\\]/)
		.includes('node_modules')
}

function pathSegments(path: string): string[] {
	return path.replace(/^(\.?\/)+/, '').split(/[/\\]/)
}

function isEditorSettingsPath(path: string): boolean {
	return pathSegments(path).slice(0, -1).includes('.vscode')
}

function isTsProjectConfigPath(path: string): boolean {
	return /^[tj]sconfig[^/\\]*\.json$/i.test(pathSegments(path).at(-1) ?? '')
}

const JSONC_OPTIONS = { allowTrailingComma: true, disallowComments: false }
const LEADING_JSONC_TRIVIA = /^(?:﻿|\s|\/\/[^\n]*(?:\n|$)|\/\*[\s\S]*?\*\/)*/
/** Repeated `plugins` keys are removed one at a time; past this many the file is kept out. */
const MAX_PLUGINS_KEYS = 8

function compilerPlugins(value: unknown): unknown {
	const options = (value as { compilerOptions?: unknown } | null)?.compilerOptions
	return typeof options === 'object' && options !== null && 'plugins' in options
		? (options as { plugins: unknown }).plugins
		: undefined
}

function parseJsonObject(text: string): Record<string, unknown> | undefined {
	const errors: ParseError[] = []
	const value = parseJsonc(text, errors, JSONC_OPTIONS)
	return errors.length === 0 && typeof value === 'object' && value !== null && !Array.isArray(value)
		? value
		: undefined
}

/**
 * `text` without its `compilerOptions.plugins` property, every other byte kept, and the
 * property's own text: it goes up to the next property, or from the end of the previous one when
 * it is last.
 */
function withoutCompilerPlugins(text: string): { text: string; property: string } | undefined {
	const root = parseJsoncTree(text, [], JSONC_OPTIONS)
	const property = root && findJsoncNode(root, ['compilerOptions', 'plugins'])?.parent
	const siblings = property?.parent?.children
	if (property?.type !== 'property' || !siblings) return undefined
	const i = siblings.indexOf(property)
	const next = siblings[i + 1]
	const previous = siblings[i - 1]
	const end = property.offset + property.length
	const removed = next
		? text.slice(0, property.offset) + text.slice(next.offset)
		: previous
			? text.slice(0, previous.offset + previous.length) + text.slice(end)
			: text.slice(0, property.parent!.offset + 1) + text.slice(end)
	return { text: removed, property: text.slice(property.offset, end) }
}

type EditorConfig = { text: string; plugins?: string } | 'unparsed' | 'unremovable'

/**
 * A TypeScript project config as the editor's language service may read it: the text unchanged
 * but for `compilerOptions.plugins`, which is removed (its text returned). Any JSON object qualifies,
 * since `extends` can name a file of any name; other files come back as they are.
 */
function editorTsConfig(path: string, content: string): EditorConfig {
	const isConfig = isTsProjectConfigPath(path)
	if (!isConfig && content.slice(content.match(LEADING_JSONC_TRIVIA)?.[0].length ?? 0)[0] !== '{') {
		return { text: content }
	}
	let text = content
	let plugins: string | undefined
	for (let attempt = 0; attempt < MAX_PLUGINS_KEYS; attempt++) {
		const value = parseJsonObject(text)
		if (value === undefined) return isConfig ? 'unparsed' : { text: content }
		if (compilerPlugins(value) === undefined) return { text, plugins }
		const removed = withoutCompilerPlugins(text)
		if (removed === undefined) return 'unremovable'
		text = removed.text
		plugins = removed.property
	}
	return 'unremovable'
}

/**
 * What the editor took out of each config: the author's `plugins`, and the last stored text
 * rebuilt from an editor edit with the `editor` text it came from, so sending it back gives the
 * editor exactly what it holds.
 */
export const UNPARSED_CONFIG_NOTICE =
	'not opened in the editor: it is not valid JSON. Fix it to open it'

export type EditorConfigMemory = Record<
	string,
	{ plugins?: string; stored?: string; editor?: string }
>

export type UiBuilderFileOptions = {
	/** What the builder already holds. */
	held?: Record<string, string>
	/** The builder runs no TS server plugins (it says so when it starts): a config that does not
	 * parse can be opened and fixed there. Otherwise it stays out of the editor. */
	unparsedConfigs?: boolean
	configs?: EditorConfigMemory
	/** Told about every file kept out of the editor or changed for it. */
	notice?: (path: string, message: string) => void
}

/**
 * The app's stored files as the UI Builder bundler is given them. Its packages come from its
 * own install into `node_modules/`, so a stored file under any `node_modules` segment would
 * be imported in place of the installed package: such keys, like directory entries, are not
 * app sources and stay out.
 */
export function uiBuilderSources(files: Record<string, string>): Record<string, string> {
	return Object.fromEntries(
		Object.entries(files).filter(([path]) => !path.endsWith('/') && !isNodeModulesPath(path))
	)
}

/**
 * The app's sources (`uiBuilderSources`) as the UI Builder editor is given them. Its editor runs a
 * language service, which reads TypeScript project configs (see `editorTsConfig`) and is
 * configured by the builder alone, so `.vscode/` files stay out too.
 *
 * A file the builder holds with exactly the stored content is its own edit coming back and is
 * passed as is, so the editor never rewrites a file the user is typing in.
 */
export function uiBuilderFiles(
	files: Record<string, string>,
	options: UiBuilderFileOptions = {}
): Record<string, string> {
	const { held, unparsedConfigs, configs, notice } = options
	const out: Record<string, string> = {}
	for (const [path, content] of Object.entries(uiBuilderSources(files))) {
		if (held !== undefined && held[path] === content) {
			out[path] = content
			continue
		}
		const memo = configs?.[path]
		if (memo?.editor !== undefined && memo.stored === content) {
			out[path] = memo.editor
			continue
		}
		if (isEditorSettingsPath(path)) {
			notice?.(path, 'not opened in the editor: its settings come from the editor itself')
			continue
		}
		const config = editorTsConfig(path, content)
		if (config === 'unparsed') {
			if (unparsedConfigs) out[path] = content
			else notice?.(path, UNPARSED_CONFIG_NOTICE)
			continue
		}
		if (config === 'unremovable') {
			notice?.(
				path,
				'not opened in the editor: its compilerOptions.plugins could not be taken out ' +
					'(repeated compilerOptions or plugins keys). Keep one of each to open it'
			)
			continue
		}
		if (config.plugins !== undefined) {
			notice?.(
				path,
				'compilerOptions.plugins is not shown in the editor and not loaded by its language ' +
					'service; it stays in the stored file'
			)
			if (configs) configs[path] = { ...configs[path], plugins: config.plugins }
		}
		out[path] = config.text
	}
	return out
}

/**
 * `text` with the author's `plugins` property put back as they wrote it, after the last of its
 * `compilerOptions`, when it parses and names no plugins of its own.
 */
function withPlugins(text: string, property: string): string | undefined {
	const value = parseJsonObject(text)
	const root = parseJsoncTree(text, [], JSONC_OPTIONS)
	if (value === undefined || !root || compilerPlugins(value) !== undefined) return undefined
	const options = findJsoncNode(root, ['compilerOptions'])
	if (!options) {
		const plugins = parseJsonObject(`{${property}}`)?.plugins
		return applyJsoncEdits(text, modifyJsonc(text, ['compilerOptions', 'plugins'], plugins, {}))
	}
	if (options.type !== 'object') return undefined
	const last = options.children?.at(-1)
	if (!last) {
		return text.slice(0, options.offset + 1) + property + text.slice(options.offset + 1)
	}
	const lineStart = text.lastIndexOf('\n', last.offset) + 1
	const indent = text.slice(lineStart, last.offset)
	const separator = /^[ \t]+$/.test(indent)
		? `${text.includes('\r\n') ? '\r\n' : '\n'}${indent}`
		: ' '
	const at = last.offset + last.length
	return `${text.slice(0, at)},${separator}${property}${text.slice(at)}`
}

/**
 * The app's files after the UI Builder reports its own: `received` is the builder's whole file
 * map and `sent` what it was last given (`uiBuilderFiles(stored, …)`). A file the builder left as
 * it was given keeps its stored text, and a stored file it was never given stays, so neither the
 * rewritten configs nor the files kept out of the editor replace what the author stored. A config
 * edited in the editor gets back the `plugins` the editor never showed (`configs`).
 */
export function filesFromUiBuilder(
	received: Record<string, string>,
	sent: Record<string, string> | undefined,
	stored: Record<string, string> | undefined,
	configs?: EditorConfigMemory
): Record<string, string> {
	if (!stored) return received
	const given = sent ?? uiBuilderFiles(stored)
	const out = { ...received }
	for (const [path, content] of Object.entries(stored)) {
		if (path in given) {
			if (path in received && received[path] === given[path]) out[path] = content
		} else if (!(path in received)) {
			out[path] = content
		}
	}
	for (const [path, memo] of Object.entries(configs ?? {})) {
		const editor = received[path]
		if (memo.plugins === undefined || editor === undefined || editor === given[path]) continue
		const restored = withPlugins(editor, memo.plugins)
		if (restored === undefined) continue
		out[path] = restored
		configs![path] = { ...memo, stored: restored, editor }
	}
	return out
}

/** Shown in the file tree, generated by `genWmillTs` — never a key of `files`. */
export const WMILL_TS_PATH = '/wmill.ts'

export function genWmillTs(runnables: Record<string, Runnable>) {
	return `// THIS FILE IS READ-ONLY
// AND GENERATED AUTOMATICALLY FROM YOUR RUNNABLES

/**
 * \`memoryId\` names the conversation a turn of an agent or a chat-mode flow belongs to: a
 * signed-in viewer's conversations are theirs alone.
 */
export declare const backend: {
${Object.entries(runnables)
	.map(
		([k, v]) =>
			`  ${k}: (args: ${hiddenRunnableToTsType(v)}, opts?: { memoryId?: string }) => Promise<any>;`
	)
	.join('\n')}
};

/**
 * Start a runnable and resolve its job id. \`memoryId\` is as for \`backend\`.
 */
export declare const backendAsync: {
${Object.entries(runnables)
	.map(
		([k, v]) =>
			`  ${k}: (args: ${hiddenRunnableToTsType(v)}, opts?: { memoryId?: string }) => Promise<string>;`
	)
	.join('\n')}
};

export type Job = {
  type: "QueuedJob" | "CompletedJob";
  id: string;
  created_at: number;
  started_at: number | undefined;
  duration_ms: number;
  success: boolean;
  args: any;
  result: any;
};

/**
 * Wait for a job to complete and return its result. Rejects if the job failed.
 * @param id
 */
export declare function waitJob(id: string): Promise<any>;

/**
 * Get a job by id and return immediately with the current state of the job
 * @param id
 */
export declare function getJob(id: string): Promise<Job>;

export type StreamUpdate = {
  new_result_stream?: string;
  stream_offset?: number;
};

/**
 * Stream job results using SSE. Calls onUpdate for each stream update,
 * and resolves with the final result when the job completes.
 * @param id - The job ID to stream
 * @param onUpdate - Optional callback for stream updates with new_result_stream data
 * @returns Promise that resolves with the final job result
 */
export declare function streamJob(id: string, onUpdate?: (data: StreamUpdate) => void): Promise<any>;
`
}
