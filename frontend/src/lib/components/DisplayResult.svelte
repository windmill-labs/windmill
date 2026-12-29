<script lang="ts">
	import DisplayResult from './DisplayResult.svelte'

	import { Highlight } from 'svelte-highlight'
	import { json } from 'svelte-highlight/languages'
	import DbtRunResult from '$lib/components/dbt/DbtRunResult.svelte'
	import { parseDbtRun } from '$lib/components/dbt/parseDbtRun'
	import {
		copyToClipboard,
		isS3ImageKey,
		parseS3Object,
		roughSizeOfObject,
		s3ImagePreviewUrl
	} from '$lib/utils'
	import ExpandableImage from '$lib/components/common/image/ExpandableImage.svelte'
	import { getImageOpener } from '$lib/components/common/image/imageOpener'
	import type { ImageResultFormat, ResultPath } from '$lib/components/sessions/previewRouter'
	import {
		downloadBlob,
		downloadViaClient,
		fetchViaClient,
		shouldDownloadViaClient
	} from '$lib/utils/downloadFile'
	import { sendUserToast } from '$lib/toast'
	import { appendViewToken } from '$lib/viewToken'
	import { apiPath } from '$lib/apiPathParams'
	import { Badge, Button, Drawer, DrawerContent } from './common'
	import {
		ClipboardCopy,
		Download,
		Table2,
		Braces,
		Brackets,
		Highlighter,
		Database,
		Eye,
		FileImage,
		FileText,
		Loader2
	} from 'lucide-svelte'
	import Tooltip from './Tooltip.svelte'
	import MeltTooltip from './meltComponents/Tooltip.svelte'
	import DataTestsResult from './DataTestsResult.svelte'
	import Portal from '$lib/components/Portal.svelte'
	import DisplayResultControlBar from './DisplayResultControlBar.svelte'

	import ObjectViewer from './propertyPicker/ObjectViewer.svelte'
	import S3FilePicker from './S3FilePicker.svelte'
	import Alert from './common/alert/Alert.svelte'
	import AutoDataTable from './table/AutoDataTable.svelte'
	import Markdown from 'svelte-exmarkdown'
	import { markdownPlugins } from './markdownPlugins'
	import {
		approvalPageHref,
		resumeRequestCredentials,
		signedResumeUrl
	} from '$lib/utils/approvalResultUrls'
	import { markdownProse } from './markdownProse'
	import Toggle from './Toggle.svelte'
	import S3ObjectHeader from './common/fileDownload/S3ObjectHeader.svelte'
	import S3TextPreview from './common/fileDownload/S3TextPreview.svelte'
	import AuthedFileUrl from './common/fileDownload/AuthedFileUrl.svelte'

	import S3ObjectTable from './common/fileDownload/S3ObjectTable.svelte'
	import { S3TableView } from './common/fileDownload/s3TableView.svelte'
	import { serverTableFormat } from './s3TableOps'
	import { isMarkdownFile } from './common/fileDownload/FileTextPreview.svelte'
	import ToggleButtonGroup from './common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from './common/toggleButton-v2/ToggleButton.svelte'
	import { isChartResult } from './display/displayCatalog'
	import { convertJsonToCsv } from './table/tableUtils'
	import HighlightTheme from './HighlightTheme.svelte'
	import type { DisplayResultUi } from './custom_ui'
	import { getContext, hasContext, createEventDispatcher, onDestroy, untrack } from 'svelte'
	import { toJsonStr } from '$lib/utils'
	import { userStore } from '$lib/stores'
	import { isOfflineReplay, isReplaying } from './recording/offlineReplay.svelte'
	import ResultStreamDisplay from './ResultStreamDisplay.svelte'
	import { twMerge } from 'tailwind-merge'
	import { sanitizeResultMarkup } from '$lib/sanitizeResultMarkup'
	import MarkupApprovalGate from './MarkupApprovalGate.svelte'
	import type { MarkupTrust } from './apps/markupTrust'
	import AgentResultDisplay from './AgentResultDisplay.svelte'
	import AgentStreamDisplay from './AgentStreamDisplay.svelte'
	import AgentTrace from './AgentTrace.svelte'
	import { isAgentStream, parseAgentErrorMessages, parseAgentResult } from './aiAgentResult'
	import { buildAgentTrace } from './agentTrace'

	const TABLE_MAX_SIZE = 5000000
	const DISPLAY_MAX_SIZE = 100000

	const IMG_KINDS = ['png', 'svg', 'jpeg', 'gif']
	const NO_SIZE_LIMIT_KINDS = [...IMG_KINDS, 'pdf', 'file', 'filename', 'html']

	const dispatch = createEventDispatcher()

	type ResultKind =
		| 'json'
		| 'table-col'
		| 'table-row'
		| 'table-row-object'
		| 'html'
		| 'png'
		| 'file'
		| 'jpeg'
		| 'gif'
		| 'error'
		| 'approval'
		| 'svg'
		| 'filename'
		| 's3object'
		| 's3object-list'
		| 'materialized'
		| 'plain'
		| 'markdown'
		| 'map'
		| 'nondisplayable'
		| 'pdf'
		| 'aiagent'
		| 'chart'
		| undefined
	let resultKind: ResultKind = $state()
	/** Kinds whose renderer leaves the page: S3/ducklake previews fetch the file or
	 * table, and `approval` renders buttons that `fetch` URLs carried in the result.
	 * A recording is caller-supplied, so on the public page those would aim a
	 * credentialed request at an arbitrary origin. */
	const REPLAY_INERT_KINDS: ResultKind[] = ['s3object', 's3object-list', 'materialized', 'approval']
	/** Kinds whose markup pulls subresources: DOMPurify stops scripting but keeps
	 * `<img src>` and SVG `<image href>`, and `map` tiles are requests by
	 * construction. Kinds absent here carry their bytes as `data:` and reach nothing,
	 * or render through a component that is itself inert on the public page —
	 * `aiagent` is the second case, via `GfmMarkdown`, which is why it renders
	 * markdown yet is not listed while `markdown` still is.
	 * Inert only on the public page, which promises to issue no requests. */
	const OFFLINE_INERT_KINDS: ResultKind[] = ['markdown', 'html', 'svg', 'map']
	let length = $state(1)

	let hasBigInt = $state(false)

	interface Props {
		result: any
		/** How to treat `result.html` / `result.svg`. Defaults to sanitizing, which is
		 * what every non-app caller wants. Low-code app display components pass
		 * `getAppMarkupTrust()`. */
		markupTrust?: MarkupTrust
		filename?: string | undefined
		disableExpand?: boolean
		jobId?: string | undefined
		/**
		 * Which run this result belongs to. Separate from `jobId`, which the replay
		 * page withholds so nothing fetches: the agent views still have to tell one
		 * run from the next, or a second one continues the first one's fold.
		 */
		runKey?: string | undefined
		/** Where `result` sits inside the job's result, for a nested render; null when it
		 * cannot be addressed from the job (an agent's structured output). */
		resultPath?: ResultPath | null
		workspaceId?: string | undefined
		hideAsJson?: boolean
		noControls?: boolean
		drawerOpen?: boolean
		nodeId?: string | undefined
		loading?: boolean | undefined
		language?: string | undefined
		appPath?: string | undefined
		customUi?: DisplayResultUi | undefined
		isTest?: boolean
		externalToolbarAvailable?: boolean
		forceJson?: boolean
		result_stream?: string | undefined
		fixTableSizingToParent?: boolean
		copilot_fix?: import('svelte').Snippet
		children?: import('svelte').Snippet
		growVertical?: boolean
	}

	let {
		result,
		markupTrust = 'sanitize',
		filename = undefined,
		disableExpand = false,
		jobId = undefined,
		runKey = undefined,
		resultPath = [],
		workspaceId = undefined,
		hideAsJson = false,
		noControls = false,
		drawerOpen = $bindable(false),
		nodeId = undefined,
		language = undefined,
		appPath = undefined,
		customUi = undefined,
		isTest = true,
		externalToolbarAvailable = false,
		forceJson = $bindable(false),
		result_stream = undefined,
		fixTableSizingToParent = false,
		copilot_fix,
		children,
		loading = false,
		growVertical = false
	}: Props = $props()
	/** What a max-iterations failure got through before it gave up, if this is one.
	 *  Empty for a run that failed before the worker tagged anything, and for one
	 *  that predates the tags reaching this payload at all — in which case the
	 *  section is not rendered rather than heading an empty box. */
	let agentErrorTrace = $derived.by(() => {
		const messages = parseAgentErrorMessages(result)
		if (!messages) return undefined
		const entries = buildAgentTrace(messages)
		return entries.length > 0 ? entries : undefined
	})

	// Build the image/PDF source URL for an S3 object. When `appPath` is set
	// (deployed app view) the read is authorized on-behalf of the app author via
	// the provenance-gated `apps_u/download_s3_file/{appPath}` endpoint; otherwise
	// (editor/preview) it uses the viewer-scoped `job_helpers/load_image_preview`.
	function s3DisplayUrl(s3object: { s3: string; storage?: string; presigned?: string }): string {
		if (!appPath) return s3ImagePreviewUrl(workspaceId ?? '', s3object)
		let url = apiPath`/api/w/${workspaceId}/apps_u/download_s3_file/${appPath}?s3=${encodeURIComponent(s3object.s3)}`
		if (s3object.storage) {
			url += `&storage=${s3object.storage}`
		}
		if (s3object.presigned) {
			url += `&${s3object.presigned}`
		}
		return url
	}

	function s3PreviewKind(
		key: unknown
	): 'table' | 'image' | 'pdf' | 'text' | 'markdown' | undefined {
		if (typeof key !== 'string') return undefined
		// Previews read the file with the viewer's rights: a logged-out viewer outside an app (a
		// public run page) has none, and gets the download only.
		if (!$userStore && !appPath) return undefined
		if (serverTableFormat(key)) return 'table'
		if (isS3ImageKey(key)) return 'image'
		if (key.endsWith('.pdf')) return 'pdf'
		if (/\.(txt|log)$/i.test(key)) return 'text'
		if (isMarkdownFile(key)) return 'markdown'
		return undefined
	}

	function isTableRow(result: any): boolean {
		return Array.isArray(result) && result.every((x) => Array.isArray(x))
	}

	function isTableCol(result: any, keys: string[]): boolean {
		return (
			!Array.isArray(result) &&
			keys.map((k) => Array.isArray(result[k])).reduce((a, b) => a && b, true)
		)
	}

	function isTableRowObject(json) {
		// check array of objects (with possible a first row of headers)
		const hasHeaders =
			Array.isArray(json[0]) &&
			json[0].length > 0 &&
			json[0].length <= 50 &&
			json[0].every((item) => typeof item === 'string')
		return isTableRowObjectInner(json, hasHeaders)
	}

	function isTableRowObjectInner(json: any, hasHeaders: boolean) {
		return (
			Array.isArray(json) &&
			json.length > (hasHeaders ? 1 : 0) &&
			json.every((item, index) => {
				if (hasHeaders && index === 0) {
					return true
				}
				if (item && typeof item === 'object') {
					let keys = Object.keys(item)
					if (keys.length > 0 && !Array.isArray(item)) {
						if (hasHeaders || keys.length <= 50) {
							return true
						}
					}
				}
				return false
			})
		)
	}

	let largeObject: boolean | undefined = $state(undefined)

	let resultApiPath = $derived(
		workspaceId && jobId
			? appendViewToken(
					nodeId
						? apiPath`/w/${workspaceId}/jobs/result_by_id/${jobId}/${nodeId}`
						: apiPath`/w/${workspaceId}/jobs_u/completed/get_result/${jobId}`
				)
			: undefined
	)
	let resultDownloadHref = $derived(
		resultApiPath
			? `/api${resultApiPath}`
			: `data:text/json;charset=utf-8,${encodeURIComponent(toJsonStr(result))}`
	)
	let resultDownloadName = $derived(`${filename ?? 'result'}.json`)

	// A result over the backend's inline cap arrives as 'WINDMILL_TOO_BIG'. Ask the backend for
	// `file.filename` alone to tell a `{ file: { content, filename } }` result. The root
	// `{ file, filename }` shape is a file only when those are its sole keys, which cannot be
	// checked without reading the large value, so it keeps the JSON download.
	let tooBigFilename: string | undefined = $state(undefined)
	let downloadingTooBigFile = $state(false)
	async function fetchResultAt(apiPath: string, jsonPath: string): Promise<unknown> {
		const r = await fetchViaClient(
			`${apiPath}${apiPath.includes('?') ? '&' : '?'}json_path=${jsonPath}`
		)
		if (!r.ok) throw new Error(`${r.status} ${r.statusText}`)
		return r.json()
	}
	$effect(() => {
		tooBigFilename = undefined
		tooBigInfo = undefined
		const apiPath = result === 'WINDMILL_TOO_BIG' ? resultApiPath : undefined
		if (!apiPath) return
		// The placeholder is drawn again (the view showed another result, then this one), so the
		// elements loaded before are no longer shown: Load starts over from the first.
		if (!untrack(() => tooBigLoaded.loading)) tooBigLoaded = { values: [], loading: false }
		let stale = false
		fetchResultAt(apiPath, 'file.filename').then(
			(name) => {
				if (!stale && typeof name === 'string') tooBigFilename = name
			},
			() => {}
		)
		// `nodeId` reads a flow step's collected results, which have no row of their own.
		if (workspaceId && jobId && !nodeId) {
			readTooBigShape(workspaceId, jobId).then(
				(shape) => {
					if (!stale && shape) tooBigInfo = { apiPath, ...shape }
				},
				() => {}
			)
		}
		return () => (stale = true)
	})
	type ResultShape = {
		type: string
		length: number
		keys?: string[]
		item_count?: number
		items?: { length: number; keys?: string[] }[]
	}
	/** A part of a large result: the image of an image result (read under its key and wrapped
	 *  back), or an element of a `render_all`. */
	type TooBigPart = {
		path: string
		index?: number
		length: number
		imageKind?: string
		wrap?: string
	}
	/** `render_all` elements read per click, and listed before the rest are counted */
	const TOO_BIG_PAGE_SIZE = 10
	const TOO_BIG_LISTED = 5
	type TooBigShape = {
		length: number
		/** The image of an image result, or the `render_all` elements the shape lists (the first 100) */
		parts: TooBigPart[]
		/** Element count, when the result is a list or a `render_all` */
		itemCount?: number
		renderAll?: boolean
	}
	let tooBigInfo = $state<({ apiPath: string } & TooBigShape) | undefined>(undefined)
	// Read only on a click: a view is mounted for every loop iteration stepped through and every
	// run card of a chat, and each would download the result. Tied to the result it was read
	// from, so a new result never shows the previous one's elements.
	type TooBigLoaded = {
		apiPath?: string
		shape?: TooBigShape
		/** The `render_all` elements read so far */
		values: unknown[]
		loading: boolean
	}
	let tooBigLoaded = $state<TooBigLoaded>({ values: [], loading: false })
	function imageKindOf(keys: string[] | undefined): string | undefined {
		return keys?.length === 1 && IMG_KINDS.includes(keys[0]) ? keys[0] : undefined
	}
	async function fetchResultShape(
		workspace: string,
		id: string,
		jsonPath?: string
	): Promise<ResultShape | undefined> {
		const query = jsonPath ? `?json_path=${jsonPath}` : ''
		const r = await fetchViaClient(
			appendViewToken(apiPath`/w/${workspace}/jobs_u/completed/get_result_shape/${id}` + query)
		)
		return r.ok ? r.json() : undefined
	}
	async function readTooBigShape(workspace: string, id: string): Promise<TooBigShape | undefined> {
		const root = await fetchResultShape(workspace, id)
		if (!root) return
		const rootImage = imageKindOf(root.keys)
		if (rootImage) {
			return {
				length: root.length,
				parts: [{ path: rootImage, length: root.length, imageKind: rootImage, wrap: rootImage }]
			}
		}
		// Only a `render_all` is split into its elements, as it is drawn element by element when
		// small. A bare list is drawn as a table, which needs every row, so it loads whole.
		if (!(root.keys?.length === 1 && root.keys[0] === 'render_all')) {
			return {
				length: root.length,
				parts: [],
				itemCount: root.type === 'array' ? root.item_count : undefined
			}
		}
		const list = await fetchResultShape(workspace, id, 'render_all')
		// A `render_all` that is not a list, or a list whose shape could not be read, loads whole
		if (list?.type !== 'array' || list.item_count === undefined) {
			return { length: root.length, parts: [] }
		}
		const items = list.items ?? []
		return {
			length: root.length,
			itemCount: list.item_count,
			renderAll: true,
			parts: items.map((item, index) => ({
				path: `render_all.${index}`,
				index,
				length: item.length,
				imageKind: imageKindOf(item.keys)
			}))
		}
	}
	function formatSize(chars: number): string {
		return chars >= 1_000_000
			? `${(chars / 1_000_000).toFixed(1)} MB`
			: `${Math.max(1, Math.round(chars / 1000))} KB`
	}
	/** Size of the `render_all` elements `from` to `to`, when the shape lists them all */
	function tooBigPageSize(shape: TooBigShape, from: number, to: number): number | undefined {
		if (shape.parts.length < to) return undefined
		return shape.parts.slice(from, to).reduce((n, p) => n + p.length, 0)
	}
	/** Reads the whole result, its image, or the next page of its `render_all`, and draws what was
	 *  read in place of the placeholder, as a result under the limit is drawn (Pretty/JSON toggle
	 *  included). A new result from the parent wins. */
	async function loadTooBig(apiPath: string, shape: TooBigShape | undefined) {
		const current: TooBigLoaded =
			tooBigLoaded.apiPath === apiPath
				? tooBigLoaded
				: { apiPath, shape, values: [], loading: false }
		if (current.loading) return
		tooBigLoaded = { ...current, loading: true }
		try {
			let next: unknown
			let values = current.values
			if (shape?.renderAll && shape.itemCount !== undefined) {
				const from = values.length
				const to = Math.min(shape.itemCount, from + TOO_BIG_PAGE_SIZE)
				const page = await Promise.all(
					Array.from({ length: to - from }, (_, i) =>
						fetchResultAt(apiPath, `render_all.${from + i}`)
					)
				)
				values = [...values, ...page]
				next = { render_all: values }
			} else {
				const part = shape?.parts[0]
				const value = part
					? await fetchResultAt(apiPath, part.path)
					: await fetchViaClient(apiPath).then((r) => {
							if (!r.ok) throw new Error(`${r.status} ${r.statusText}`)
							return r.json()
						})
				next = part?.wrap ? { [part.wrap]: value } : value
			}
			if (resultApiPath !== apiPath || tooBigLoaded.apiPath !== apiPath) return
			tooBigLoaded = { ...tooBigLoaded, values }
			result = next
		} catch (e) {
			sendUserToast(`Could not load the result: ${e instanceof Error ? e.message : e}`, true)
		} finally {
			if (tooBigLoaded.apiPath === apiPath) tooBigLoaded = { ...tooBigLoaded, loading: false }
		}
	}
	function base64ToBytes(content: string): Uint8Array<ArrayBuffer> {
		const bin = atob(content)
		// Filled byte by byte: a per-character array is several times the file's size
		const bytes = new Uint8Array(bin.length)
		for (let i = 0; i < bin.length; i++) bytes[i] = bin.charCodeAt(i)
		return bytes
	}
	async function downloadTooBigFile(apiPath: string, name: string) {
		downloadingTooBigFile = true
		try {
			const content = await fetchResultAt(apiPath, 'file.content')
			if (typeof content !== 'string' || !content) throw new Error('the result has no file content')
			// A blob, not a data: URL, which browsers cap well below a large file's size
			downloadBlob(new Blob([base64ToBytes(content)]), name)
		} catch (e) {
			sendUserToast(`Download failed: ${e instanceof Error ? e.message : e}`, true)
		} finally {
			downloadingTooBigFile = false
		}
	}

	function checkIfS3(result: any, keys: string[]) {
		return keys.includes('s3') && typeof result.s3 === 'string'
	}

	// The materialize-run summary — `[{ materialized: 'ducklake://…', rows,
	// snapshot_id }]` or the bare object. The shape is narrow (a `ducklake://`
	// value plus a `snapshot_id` key) so an ordinary user result isn't hijacked.
	function parseMaterializedResult(
		res: any
	):
		| { materialized: string; partition?: string; rows?: number; snapshot_id?: number | null }
		| undefined {
		const obj = Array.isArray(res) && res.length === 1 ? res[0] : res
		if (
			obj &&
			typeof obj === 'object' &&
			typeof obj.materialized === 'string' &&
			obj.materialized.startsWith('ducklake://') &&
			'snapshot_id' in obj
		) {
			return obj
		}
		return undefined
	}

	let showMaterializedPreview = $state(true)
	let is_render_all = $state(false)
	/** `roughSizeOfObject` of the result: UTF-16 bytes, two per character. */
	let loadedResultBytes = $state(0)
	let download_as_csv = $state(false)
	function inferResultKind(result: any) {
		// Reset first: the same view is reused across results (the runs page's preview), and the
		// early returns below would keep a previous `render_all` or table's flags.
		is_render_all = false
		download_as_csv = false
		// The whole string, on one line: text that mentions an `s3://` URI is a plain string.
		if (typeof result === 'string' && result.match(/^s3:\/\/[^/]*\/.+$/)) {
			largeObject = false
			return 's3object'
		}
		try {
			if (result === 'WINDMILL_TOO_BIG') {
				largeObject = true
				return 'json'
			}
		} catch (err) {
			return 'nondisplayable'
		}

		if (result !== undefined) {
			download_as_csv = false
			if (typeof result === 'string') {
				length = 0
				largeObject = false
				is_render_all = false
				return 'plain'
			}
			try {
				let keys = result && typeof result === 'object' ? Object.keys(result) : []

				if (parseMaterializedResult(result)) {
					largeObject = false
					is_render_all = false
					return 'materialized'
				}

				// Classified before the size caps below: an agent's answer stays small
				// however long its conversation grows, so a run with a long trace
				// must not fall back to the JSON tree that hides the answer inside it.
				// `largeObject` is still set honestly, so switching to JSON gets the
				// same too-big handling as any other oversized result.
				if (parseAgentResult(result)) {
					is_render_all = false
					loadedResultBytes = roughSizeOfObject(result)
					largeObject = loadedResultBytes > DISPLAY_MAX_SIZE
					return 'aiagent'
				}

				is_render_all =
					keys.length == 1 && keys.includes('render_all') && Array.isArray(result['render_all'])

				let size = roughSizeOfObject(result)
				loadedResultBytes = size
				console.debug('size of object', size)
				// Otherwise, check if the result is too large (10kb) for json

				// An image, file, pdf or html result is drawn whatever its size
				if (
					size > TABLE_MAX_SIZE &&
					!(keys.length === 1 && NO_SIZE_LIMIT_KINDS.includes(keys[0]))
				) {
					largeObject = true
					if (Array.isArray(result) && isTableRowObject(result)) {
						download_as_csv = true
					}
					return 'json'
				} else {
					largeObject = size > DISPLAY_MAX_SIZE
				}

				if (!largeObject) {
					hasBigInt = checkIfHasBigInt(result)
					if (hasBigInt) {
						return 'json'
					}
				}

				if (Array.isArray(result)) {
					if (result.length === 0) {
						return 'json'
					} else if (
						result.every((elt) => typeof elt === 'object' && checkIfS3(elt, Object.keys(elt)))
					) {
						largeObject = result.length > 100
						if (largeObject) {
							return 'json'
						}
						return 's3object-list'
					} else if (isTableRow(result)) {
						return 'table-row'
					} else if (isTableRowObject(result)) {
						return 'table-row-object'
					} else {
						return 'json'
					}
				} else if (
					keys.length === 1 &&
					['table-row', 'table-row-object', 'table-col'].includes(keys[0])
				) {
					return keys[0] as 'table-row' | 'table-row-object' | 'table-col'
				}

				if (keys.length != 0) {
					// Only a chart the catalog accepts: any other `{ chart }` result stays JSON. The
					// catalog caps its rows, so it is exempt from the display size limit.
					if (keys.length == 1 && keys[0] === 'chart' && isChartResult(result)) {
						return 'chart'
					} else if (
						keys.length == 1 &&
						[...IMG_KINDS, 'html', 'map', 'pdf', 'file', 'error'].includes(keys[0])
					) {
						return !largeObject || NO_SIZE_LIMIT_KINDS.includes(keys[0])
							? (keys[0] as ResultKind)
							: 'json'
					} else if (
						!largeObject &&
						keys.includes('windmill_content_type') &&
						result['windmill_content_type'].startsWith('text/')
					) {
						return 'plain'
					} else if (keys.length === 2 && keys.includes('file') && keys.includes('filename')) {
						return 'file'
					} else if (
						keys.length === 3 &&
						keys.includes('file') &&
						keys.includes('filename') &&
						keys.includes('autodownload')
					) {
						// Not via REPLAY_INERT_KINDS: this download is a side effect *inside* kind
						// inference, already done by the time a caller could reclassify. Replaying
						// must never write caller-chosen bytes into the viewer's downloads.
						if (result.autodownload && !isReplaying()) {
							const a = document.createElement('a')

							a.href = 'data:application/octet-stream;base64,' + result.file
							a.download = result.filename
							a.click()
						}
						return 'file'
					} else if (
						!largeObject &&
						keys.includes('resume') &&
						keys.includes('cancel') &&
						keys.includes('approvalPage')
					) {
						return 'approval'
					} else if (!largeObject && checkIfS3(result, keys)) {
						return 's3object'
					} else if (
						!largeObject &&
						keys.length === 1 &&
						(keys[0] === 'md' || keys[0] === 'markdown')
					) {
						return 'markdown'
					} else if (!largeObject && isTableCol(result, keys)) {
						return 'table-col'
					} else if (keys.length < 1000 && keys.includes('wm_renderer')) {
						const renderer = result['wm_renderer']
						if (
							typeof renderer === 'string' &&
							(!largeObject || NO_SIZE_LIMIT_KINDS.includes(renderer)) &&
							[
								'json',
								'html',
								'png',
								'file',
								'jpeg',
								'gif',
								'svg',
								'filename',
								's3object',
								'plain',
								'markdown',
								'map',
								'pdf'
							].includes(renderer)
						) {
							return renderer as ResultKind
						}
					}
				}
			} catch (err) {}
		} else {
			largeObject = false
			is_render_all = false
		}
		return 'json'
	}

	let jsonViewer: Drawer | undefined = $state()
	let s3FileViewer: S3FilePicker | undefined = $state()
	// The file browser is only mounted with the result's controls.
	let canExplore = $derived(!!$userStore && !disableExpand && !noControls)

	function checkIfHasBigInt(result: any) {
		if (typeof result === 'number' && Number.isInteger(result) && !Number.isSafeInteger(result)) {
			return true
		}

		if (Array.isArray(result)) {
			return result.some(checkIfHasBigInt)
		}

		if (result && typeof result === 'object') {
			return Object.values(result).some(checkIfHasBigInt)
		}
		return false
	}

	const imageOpener = getImageOpener()

	/** In a session, an image result opens in the preview panel. Only a result whose job is
	 * known: the tab refetches it from there, and a result shown without one (a replay, a
	 * value an app computed) keeps expanding in place. */
	function openResultImage(format: ImageResultFormat): (() => void) | undefined {
		if (!imageOpener || !jobId || !workspaceId || !resultPath) return undefined
		const opener = imageOpener
		const job = jobId
		const workspace = workspaceId
		const node = nodeId
		const path = resultPath
		const at = path.length ? ` #${path.filter((k) => typeof k === 'number').join('.')}` : ''
		return () =>
			opener(
				{
					kind: 'result',
					workspace,
					jobId: job,
					format,
					...(node ? { nodeId: node } : {}),
					...(path.length ? { path } : {})
				},
				(node ? `${node} result` : `Result ${job.slice(-8)}`) + at
			)
	}

	function openS3Image(s3object: {
		s3: string
		storage?: string
		presigned?: string
	}): (() => void) | undefined {
		if (!imageOpener) return undefined
		const opener = imageOpener
		const url = s3DisplayUrl(s3object)
		return () => opener({ kind: 'url', url }, s3object.s3.split('/').pop() || s3object.s3)
	}

	function contentOrRootString(obj: string | { filename: string; content: string } | undefined) {
		if (obj == undefined || obj == null) {
			return ''
		}
		if (typeof obj === 'string') {
			return obj
		} else if (typeof obj === 'object') {
			return obj?.['content']
		} else {
			return ''
		}
	}

	// An html/svg result is attacker-authored: any member can return one and a
	// higher-privileged user may view it. Every `{@html}` of result markup must go
	// through here, or it becomes stored XSS (GHSA-gh2j-49rx-4464). `approval` renders
	// verbatim too, so it must stay behind MarkupApprovalGate at the call site.
	function renderResultMarkup(markup: string | { filename: string; content: string } | undefined) {
		const str = contentOrRootString(markup) || ''
		return markupTrust === 'sanitize' ? sanitizeResultMarkup(str) : str
	}

	function handleArrayOfObjectsHeaders(json: any) {
		// handle possible a first row of headers
		if (
			Array.isArray(json) &&
			json.length > 0 &&
			Array.isArray(json[0]) &&
			json[0].length > 0 &&
			json[0].every((item) => typeof item === 'string')
		) {
			const headers = json[0]
			const rows: { [key: string]: string }[] = new Array(json.length - 1)

			for (let i = 1; i < json.length; i++) {
				const obj: { [key: string]: string } = {}
				const row = json[i]

				for (let j = 0; j < headers.length; j++) {
					obj[headers[j]] = row[headers[j]]
				}

				rows[i - 1] = obj
			}

			return rows
		}

		return json
	}

	// The explicit column order from a leading header row (see
	// handleArrayOfObjectsHeaders). Returned as an array so the order survives:
	// baking it into object keys loses integer-like names like "1234", which JS
	// enumerates first in ascending numeric order.
	function getForcedColumnOrder(json: any): string[] | undefined {
		if (
			Array.isArray(json) &&
			json.length > 0 &&
			Array.isArray(json[0]) &&
			json[0].length > 0 &&
			json[0].every((item) => typeof item === 'string')
		) {
			return json[0]
		}
		return undefined
	}

	type InputObject = { [key: string]: number[] }

	function objectOfArraysToObjects(input: InputObject): any[] {
		const maxLength = Math.max(...Object.values(input).map((arr) => arr.length))
		const result: Array<{
			[key: string]: number | null
		}> = []

		for (let i = 0; i < maxLength; i++) {
			const obj: { [key: string]: number | null } = {}

			for (const key of Object.keys(input)) {
				if (i < input[key].length) {
					obj[key] = input[key][i]
				} else {
					obj[key] = null
				}
			}

			result.push(obj)
		}

		return result
	}

	function arrayOfRowsToObjects(input: any) {
		if (Array.isArray(input) && input.length > 0) {
			// handle possible first row of headers
			if (
				input.length > 1 &&
				Array.isArray(input[0]) &&
				input[0].length > 0 &&
				input[0].every((item) => typeof item === 'string')
			) {
				const headers = input[0]
				const rows = input.slice(1)

				return rows.map((row) => {
					const obj: { [key: string]: string } = {}

					for (let i = 0; i < headers.length; i++) {
						obj[headers[i]] = row[i]
					}

					return obj
				})
			} else {
				return input
			}
		}
		return []
	}

	export function openDrawer() {
		jsonViewer?.openDrawer()
	}

	let globalForceJson: boolean = $state(false)

	// Rows of an S3 list whose preview is open, and those opened once: a hidden preview stays
	// mounted, so a table keeps its rows, scroll and search. By row index, since a list can
	// repeat a key; tied to the result so another result starts closed.
	let s3ListPreviews: { result: unknown; open: number[]; mounted: number[] } = $state.raw({
		result: undefined,
		open: [],
		mounted: []
	})
	let s3ListOpen = $derived(s3ListPreviews.result === result ? s3ListPreviews.open : [])
	let s3ListMounted = $derived(s3ListPreviews.result === result ? s3ListPreviews.mounted : [])
	function toggleS3ListPreview(index: number) {
		const open = s3ListOpen.includes(index)
		s3ListPreviews = {
			result,
			open: open ? s3ListOpen.filter((i) => i !== index) : [...s3ListOpen, index],
			mounted: s3ListMounted.includes(index) ? s3ListMounted : [...s3ListMounted, index]
		}
	}
	// The two below are also tied to the result: a rerun that writes the same key is a new file,
	// and must not open with the previous run's filters or separator.
	// Keyed by storage too: the same key in two storages is two files.
	function s3FileId(s3object: { s3: string; storage?: string }) {
		return `${s3object.storage ?? ''}\u0000${s3object.s3}`
	}
	/** The markdown files shown as their source rather than rendered, by `s3FileId`. */
	let markdownSource: { result: unknown; ids: string[] } = $state.raw({
		result: undefined,
		ids: []
	})
	let markdownSourceIds = $derived(markdownSource.result === result ? markdownSource.ids : [])
	function showsMarkdownSource(s3object: { s3: string; storage?: string }) {
		return markdownSourceIds.includes(s3FileId(s3object))
	}
	function setMarkdownSource(s3object: { s3: string; storage?: string }, source: boolean) {
		const id = s3FileId(s3object)
		markdownSource = {
			result,
			ids: source ? [...markdownSourceIds, id] : markdownSourceIds.filter((i) => i !== id)
		}
	}
	// Not reactive: filled while rendering, each entry holding its own state.
	let s3TableViews: { result: unknown; views: Map<string, S3TableView> } = {
		result: undefined,
		views: new Map()
	}
	function s3TableView(s3object: { s3: string; storage?: string }) {
		if (s3TableViews.result !== result) s3TableViews = { result, views: new Map() }
		const id = s3FileId(s3object)
		let view = s3TableViews.views.get(id)
		if (!view) s3TableViews.views.set(id, (view = new S3TableView()))
		return view
	}

	const disableTooltips = hasContext('disableTooltips')
		? getContext('disableTooltips') === true
		: false

	let resultHeaderHeight = $state(0)

	let toolbarLocation: 'self' | 'external' | undefined = $state(undefined)
	function chooseToolbarLocation(shouldShowToolbar: boolean, resultHeaderHeight: number) {
		if (!shouldShowToolbar) {
			toolbarLocation = undefined
		} else if (externalToolbarAvailable && resultHeaderHeight < 16) {
			toolbarLocation = 'external'
		} else {
			toolbarLocation = 'self'
		}
		dispatch('toolbar-location-changed', toolbarLocation)
	}

	export function getToolbarLocation() {
		return toolbarLocation
	}

	onDestroy(() => {
		dispatch('toolbar-location-changed', undefined)
	})

	$effect(() => {
		;[result]
		const replaying = isReplaying()
		const offlineReplay = isOfflineReplay()
		untrack(() => {
			resultKind = inferResultKind(result)
			// A recording carries the result JSON, nothing the result points at, and a
			// replay has no session to go get it: show the recorded value instead.
			const inert =
				(replaying && REPLAY_INERT_KINDS.includes(resultKind)) ||
				(offlineReplay && OFFLINE_INERT_KINDS.includes(resultKind))
			if (inert) {
				resultKind = 'json'
				largeObject = false
			}
		})
	})
	$effect(() => {
		chooseToolbarLocation(
			!is_render_all &&
				resultKind != 'nondisplayable' &&
				result != undefined &&
				length != undefined &&
				largeObject != undefined &&
				!disableExpand &&
				!noControls,
			resultHeaderHeight
		)
	})

	// Per-test breakdown of a managed `// materialize` run. On success it rides the
	// result as `data_tests`; on failure the job result is the error, whose message
	// is the worker's breakdown text, parsed back into the same shape so the
	// checklist shows either way. Inert for every other DisplayResult use.
	let dataTests = $derived.by(() => {
		// `DataTestsResult` renders an item per entry, and the message-derived branch
		// below builds them from *lines of text*, so no bound on the result's structure
		// can see them. A run with this many tests is unreadable anyway, and the cap has
		// to live where the parse happens rather than be predicted from the payload.
		const MAX_RENDERED = 1000
		// A per-test `sample` arrives as its own JSON string, so nothing that measures
		// the enclosing result's structure can see inside it — parsing an 8 MB string of
		// `{}` would allocate millions of objects before any row cap applied. Bound the
		// text first, then the rows.
		const MAX_SAMPLE_CHARS = 256 * 1024
		const MAX_SAMPLE_ROWS = 1000
		const capped = <T,>(tests: T[]): T[] =>
			tests.length > MAX_RENDERED ? tests.slice(0, MAX_RENDERED) : tests
		// Both shapes carry `[{ test, violating, sample? }]`. The sample may arrive as
		// a JSON string and is optional by contract, so anything malformed degrades to
		// no sample — never to a dropped checklist.
		const normalize = (
			dt: any
		): Array<{ test: string; violating: number; sample?: Record<string, any>[] }> | undefined => {
			if (typeof dt === 'string') {
				try {
					dt = JSON.parse(dt)
				} catch {
					return undefined
				}
			}
			if (
				!Array.isArray(dt) ||
				dt.length === 0 ||
				!dt.every((x) => x && typeof x.test === 'string' && typeof x.violating === 'number')
			) {
				return undefined
			}
			return dt.map((x) => {
				let sample = x.sample
				if (typeof sample === 'string') {
					try {
						sample = sample.length > MAX_SAMPLE_CHARS ? undefined : JSON.parse(sample)
					} catch {
						sample = undefined
					}
				}
				if (!Array.isArray(sample) || !sample.every((r) => r && typeof r === 'object')) {
					sample = undefined
				} else if (sample.length > MAX_SAMPLE_ROWS) {
					sample = sample.slice(0, MAX_SAMPLE_ROWS)
				}
				return { test: x.test, violating: x.violating, sample }
			})
		}
		// Success: structured column on the summary row.
		const row = Array.isArray(result) ? (result as any)?.[0] : (result as any)
		const fromRow = normalize(row?.data_tests)
		if (fromRow) return capped(fromRow)
		// Failure: the worker attaches the same structured breakdown (plus
		// per-failed-test samples) to the error payload.
		const fromError = normalize((result as any)?.error?.data_tests)
		if (fromError) return capped(fromError)
		// Failure fallback for results predating the structured error payload:
		// parse the worker's breakdown out of the error message.
		const msg = (result as any)?.error?.message
		if (typeof msg === 'string' && msg.includes('data tests failed on')) {
			const out: Array<{ test: string; violating: number }> = []
			for (const line of msg.split('\n')) {
				if (out.length >= MAX_RENDERED) break
				const fail = line.match(/^\s*✗\s*(.+?)\s*—\s*(\d+)\s+violating/)
				const pass = line.match(/^\s*✓\s*(.+?)\s*$/)
				if (fail) out.push({ test: fail[1], violating: parseInt(fail[2], 10) })
				else if (pass) out.push({ test: pass[1], violating: 0 })
			}
			if (out.length > 0) return out
		}
		return undefined
	})

	// Per-node breakdown of a dbt invocation, rendered above the raw result. On
	// success it IS the result; on failure the worker puts the same JSON in the
	// error message after the exit-status line, and that is the case worth
	// rendering — the failing node is what the user came for. Inert (undefined)
	// for every other DisplayResult use.
	let dbtRun = $derived(parseDbtRun(result))
</script>

{#snippet s3Preview(s3object: {
	s3: string
	storage?: string
	presigned?: string
	disable_download?: boolean
})}
	{@const kind = s3PreviewKind(s3object?.s3)}
	{#if kind === 'table'}
		<S3ObjectTable {s3object} {workspaceId} {appPath} view={s3TableView(s3object)} />
	{:else if kind === 'image'}
		<AuthedFileUrl url={s3DisplayUrl(s3object)}>
			{#snippet children(src)}
				<div class="h-full p-3">
					<ExpandableImage
						alt="Preview of {s3object?.s3}"
						title={s3object?.s3}
						class="w-auto h-full"
						{src}
						onOpen={openS3Image(s3object)}
					/>
				</div>
			{/snippet}
		</AuthedFileUrl>
	{:else if kind === 'pdf'}
		<AuthedFileUrl url={s3DisplayUrl(s3object)}>
			{#snippet children(src)}
				<div class="h-96 overflow-hidden" data-interactive>
					{#await import('$lib/components/display/PdfViewer.svelte')}
						<Loader2 class="animate-spin" />
					{:then Module}
						<Module.default allowFullscreen source={src} />
					{/await}
				</div>
			{/snippet}
		</AuthedFileUrl>
	{:else if kind === 'text' || kind === 'markdown'}
		<S3TextPreview
			{s3object}
			{workspaceId}
			{appPath}
			markdown={kind === 'markdown'}
			markdownSource={showsMarkdownSource(s3object)}
		/>
	{/if}
{/snippet}

<HighlightTheme />

{#if dataTests}
	<DataTestsResult tests={dataTests} />
{/if}

{#if dbtRun}
	<DbtRunResult run={dbtRun} />
{/if}

{#if result_stream && result == undefined}
	<div class="flex flex-col w-full gap-2">
		<div class="flex items-center gap-2 text-secondary text-xs">
			<Loader2 class="animate-spin" size={14} /> Streaming result
		</div>
		{#if isAgentStream(result_stream)}
			<!-- An agent streams one JSON event per line, so the raw stream is a wall of
			     event objects rather than the answer being written. -->
			<AgentStreamDisplay raw={result_stream} streamKey={runKey ?? jobId} />
		{:else}
			<ResultStreamDisplay {result_stream} />
		{/if}
	</div>
{:else if is_render_all}
	<div class="flex flex-col w-full gap-2">
		{#if !noControls}
			<!-- Wraps, so in a narrow pane (a flow step's node panel) the toolbar takes its own line
			instead of running out of the pane -->
			<div class="flex flex-row flex-wrap items-center justify-between gap-2">
				<div class="text-primary text-sm">
					<ToggleButtonGroup
						selected={globalForceJson ? 'json' : 'pretty'}
						on:selected={(ev) => {
							globalForceJson = ev.detail === 'json'
						}}
					>
						{#snippet children({ item })}
							<ToggleButton value="pretty" label="Pretty" icon={Highlighter} {item} />
							<ToggleButton value="json" label="JSON" icon={Braces} {item} />
						{/snippet}
					</ToggleButtonGroup>
				</div>
				<DisplayResultControlBar
					{customUi}
					{filename}
					{workspaceId}
					{jobId}
					{nodeId}
					{result}
					{disableTooltips}
					{disableExpand}
					on:open-drawer={() => openDrawer()}
				/>
			</div>
		{/if}
		<!-- A size container: below 400px (a flow step's node panel) the element cards drop their
		border and padding, whose width an element as wide as the pane would no longer fit in -->
		<div class="flex flex-col w-full gap-3 [container-type:inline-size]">
			{#each result['render_all'] as res, i}
				<!-- Drops the 160px floor a result pane keeps, so a short element hugs its content -->
				<div
					class="min-w-0 [@container(min-width:400px)]:rounded-md [@container(min-width:400px)]:border [@container(min-width:400px)]:p-3 [&>div]:min-h-0 [&>div>div.grow]:overflow-x-auto [&>div>div.grow]:pb-2"
				>
					<DisplayResult
						{noControls}
						result={res}
						resultPath={resultPath ? [...resultPath, 'render_all', i] : null}
						{markupTrust}
						{filename}
						{disableExpand}
						{jobId}
						{nodeId}
						{workspaceId}
						{appPath}
						forceJson={globalForceJson}
						hideAsJson={true}
					/>
				</div>
			{/each}
			{#if tooBigLoaded.apiPath === resultApiPath && tooBigLoaded.shape?.itemCount !== undefined && tooBigLoaded.values.length < tooBigLoaded.shape.itemCount}
				{@const shape = tooBigLoaded.shape}
				{@const done = tooBigLoaded.values.length}
				{@const next = Math.min(shape.itemCount ?? 0, done + TOO_BIG_PAGE_SIZE)}
				{@const nextSize = tooBigPageSize(shape, done, next)}
				<div class="flex flex-row flex-wrap items-center justify-center gap-3 py-2">
					<span class="text-xs text-secondary">{done} of {shape.itemCount} loaded</span>
					<Button
						variant="default"
						unifiedSize="sm"
						disabled={tooBigLoaded.loading}
						startIcon={{ icon: tooBigLoaded.loading ? Loader2 : Eye }}
						onclick={() => {
							if (resultApiPath) loadTooBig(resultApiPath, shape)
						}}
					>
						Load {next - done} more{nextSize ? ` (${formatSize(nextSize)})` : ''}
					</Button>
				</div>
			{/if}
		</div>
	</div>
{:else if resultKind === 'nondisplayable'}
	<div class="text-red-400">Non displayable object</div>
{:else}
	<div
		class={twMerge(
			'inline-highlight relative grow flex flex-col',
			['plain', 'markdown'].includes(resultKind ?? '') ? 'min-h-0' : 'min-h-[160px]',
			growVertical ? '' : 'h-full'
		)}
	>
		{#if result != undefined && length != undefined && largeObject != undefined}
			<div class="flex justify-between items-center w-full">
				<div
					class="text-primary text-sm flex flex-row gap-2 items-center"
					bind:clientHeight={resultHeaderHeight}
				>
					{#if !hideAsJson && resultKind !== 'json' && (typeof result === 'object' || resultKind === 's3object')}<ToggleButtonGroup
							selected={forceJson ? 'json' : resultKind?.startsWith('table-') ? 'table' : 'pretty'}
							on:selected={(ev) => {
								forceJson = ev.detail === 'json'
							}}
						>
							{#snippet children({ item })}
								{#if ['table-col', 'table-row', 'table-row-object'].includes(resultKind ?? '')}
									<ToggleButton size="sm" value="table" label="Table" icon={Table2} {item} />
								{:else}
									<ToggleButton size="sm" value="pretty" label="Pretty" icon={Highlighter} {item} />
								{/if}
								<ToggleButton size="sm" value="json" label="JSON" icon={Braces} {item} />
							{/snippet}
						</ToggleButtonGroup>
					{/if}
				</div>

				<div class="text-secondary text-xs flex gap-2.5 z-10 items-center">
					{#if customUi?.disableAiFix !== true}
						{@render copilot_fix?.()}
					{/if}
					{#if toolbarLocation === 'self'}
						<!-- TODO : When svelte 5 is released, use a snippet to pass the toolbar to a parent -->
						<DisplayResultControlBar
							{customUi}
							{filename}
							{workspaceId}
							{jobId}
							{nodeId}
							{result}
							{disableTooltips}
							on:open-drawer={() => openDrawer()}
						/>
					{/if}
				</div>
			</div>
			<div class="grow relative">
				{#if !forceJson && resultKind === 'table-col'}
					{@const data =
						typeof result === 'object' && 'table-col' in result ? result['table-col'] : result}
					<AutoDataTable
						class={fixTableSizingToParent
							? 'absolute inset-0 [&>div]:h-full [&>div]:min-h-[10rem]'
							: ''}
						objects={objectOfArraysToObjects(data)}
					/>
				{:else if !forceJson && resultKind === 'table-row'}
					{@const data =
						typeof result === 'object' && 'table-row' in result ? result['table-row'] : result}
					<AutoDataTable
						class={fixTableSizingToParent
							? 'absolute inset-0 [&>div]:h-full [&>div]:min-h-[10rem]'
							: ''}
						objects={arrayOfRowsToObjects(data)}
					/>
				{:else if !forceJson && resultKind === 'table-row-object'}
					{@const data =
						typeof result === 'object' && 'table-row-object' in result
							? result['table-row-object']
							: result}
					<AutoDataTable
						class={fixTableSizingToParent
							? 'absolute inset-0 [&>div]:h-full [&>div]:min-h-[10rem]'
							: ''}
						objects={handleArrayOfObjectsHeaders(data)}
						headerOrder={getForcedColumnOrder(data)}
					/>
				{:else if !forceJson && resultKind === 'html'}
					<div class="h-full">
						{#if markupTrust === 'approval'}
							<MarkupApprovalGate>
								{#snippet children()}
									<!-- eslint-disable-next-line svelte/no-at-html-tags -->
									{@html renderResultMarkup(result.html)}
								{/snippet}
							</MarkupApprovalGate>
						{:else}
							<!-- eslint-disable-next-line svelte/no-at-html-tags -->
							{@html renderResultMarkup(result.html)}
						{/if}
					</div>
				{:else if !forceJson && resultKind === 'chart'}
					{#await import('./display/ChartResult.svelte')}
						<Loader2 class="animate-spin" />
					{:then Module}
						<Module.default chart={result.chart} />
					{/await}
				{:else if !forceJson && resultKind === 'map'}
					<div class="h-full" data-interactive>
						{#await import('./MapResult.svelte')}
							<Loader2 class="animate-spin" />
						{:then Module}
							<Module.default
								lat={result.map.lat}
								lon={result.map.lon}
								zoom={result.map.zoom}
								markers={result.map.markers}
							/>
						{/await}
					</div>
				{:else if !forceJson && resultKind === 'png'}
					<div class="h-full pt-2">
						<ExpandableImage
							alt="png rendered"
							class="w-auto h-full"
							onOpen={openResultImage('png')}
							src="data:image/png;base64,{contentOrRootString(result.png)}"
						/>
					</div>
				{:else if !forceJson && resultKind === 'jpeg'}
					<div class="h-full pt-2">
						<ExpandableImage
							alt="jpeg rendered"
							class="w-auto h-full"
							onOpen={openResultImage('jpeg')}
							src="data:image/jpeg;base64,{contentOrRootString(result.jpeg)}"
						/>
					</div>
				{:else if !forceJson && resultKind === 'svg'}
					{@const svgMarkup = contentOrRootString(result.svg) || ''}
					<div>
						<a
							download="windmill.svg"
							href="data:image/svg+xml;charset=utf-8,{encodeURIComponent(svgMarkup)}">Download</a
						>
					</div>
					<div class="h-full overflow-auto">
						{#if markupTrust === 'approval'}
							<MarkupApprovalGate>
								{#snippet children()}
									<!-- eslint-disable-next-line svelte/no-at-html-tags -->
									{@html renderResultMarkup(result.svg)}
								{/snippet}
							</MarkupApprovalGate>
						{:else}
							<!-- eslint-disable-next-line svelte/no-at-html-tags -->
							{@html renderResultMarkup(result.svg)}
						{/if}
					</div>
				{:else if !forceJson && resultKind === 'gif'}
					<div class="h-full pt-2">
						<ExpandableImage
							alt="gif rendered"
							class="w-auto h-full"
							onOpen={openResultImage('gif')}
							src="data:image/gif;base64,{contentOrRootString(result.gif)}"
						/>
					</div>
				{:else if !forceJson && resultKind === 'pdf'}
					<div class="h-96 mt-2 border">
						{#await import('$lib/components/display/PdfViewer.svelte')}
							<Loader2 class="animate-spin" />
						{:then Module}
							<Module.default
								allowFullscreen
								source="data:application/pdf;base64,{contentOrRootString(result.pdf)}"
							/>
						{/await}
					</div>
				{:else if !forceJson && resultKind === 'plain'}<div class="h-full text-2xs"
						><pre class="whitespace-pre-wrap"
							>{typeof result === 'string' ? result : result?.['result']}</pre
						>{#if !noControls && !loading}
							<div class="flex">
								<Button
									on:click={() =>
										copyToClipboard(typeof result === 'string' ? result : result?.['result'])}
									variant="subtle"
									unifiedSize="sm"
									endIcon={{ icon: ClipboardCopy }}
								>
									Copy
								</Button>
							</div>
						{/if}
					</div>
				{:else if !forceJson && resultKind === 'file'}
					<div>
						<a
							download={result.filename ?? result.file?.filename ?? 'windmill.file'}
							href="data:application/octet-stream;base64,{contentOrRootString(result.file)}"
							>Download</a
						>
					</div>
				{:else if !forceJson && resultKind === 'error' && result?.error}
					<div class="flex flex-col items-start">
						<span class="text-red-500 pt-2 font-semibold !text-xs whitespace-pre-wrap"
							>{#if result.error.name || result.error.message}{result.error.name}: {result.error
									.message}{:else}{JSON.stringify(result.error, null, 4)}{/if}</span
						>
						<pre class="text-xs pt-2 whitespace-pre-wrap text-primary"
							>{result.error.stack ?? ''}</pre
						>
						{#if result.error?.extra}
							<pre class="text-xs pt-2 whitespace-pre-wrap text-primary"
								>{JSON.stringify(result.error.extra, null, 4)}</pre
							>
						{/if}
						{@render children?.()}
					</div>
					{#if agentErrorTrace}
						<!-- A run stopped by max_iterations fails, so the error above is what it
						     returned. What it managed to do rides inside that error and is the
						     whole reason to look at such a run, so it is added under the error
						     rather than replacing it. -->
						<div class="flex flex-col gap-1 pt-4 w-full min-w-0">
							<span class="text-emphasis text-xs font-semibold">Trace</span>
							<AgentTrace entries={agentErrorTrace} {workspaceId} />
						</div>
					{/if}
					{#if !isTest && language === 'bun'}
						<div class="pt-20"></div>
						<Alert size="xs" type="info" title="Seeing an odd error?">
							Bun script are bundled for performance reasons. If you see an odd error that doesn't
							appear when testing (which doesn't use bundling), try putting <code>//nobundling</code
							> at the top of your script to disable bundling and feel free to mention it to the Windmill's
							team.
						</Alert>
					{/if}
					{#if language === 'python3' && result?.error?.message?.includes('ImportError: cannot import name')}
						<Alert size="xs" type="info" title="Seeing an odd import error?">
							Python requirements inference may be inaccurate. This is due to the fact that
							requirement names can vary from package names they provide. Try to <a
								href="https://www.windmill.dev/docs/advanced/dependencies_in_python#pinning-dependencies-and-requirements"
								target="_blank"
								rel="noopener noreferrer">manually pin requirements</a
							>
						</Alert>
					{/if}
					{#if language === 'python3' && result?.error?.message?.startsWith('execution error:\npip compile failed')}
						<Alert size="xs" type="info" title="Seeing an odd resolution error?">
							Python requirements inference may be inaccurate. This is due to the fact that
							requirement names can vary from package names they provide. Try to <a
								href="https://www.windmill.dev/docs/advanced/dependencies_in_python#pinning-dependencies-and-requirements"
								target="_blank"
								rel="noopener noreferrer">manually pin requirements</a
							>
						</Alert>
					{/if}
				{:else if !forceJson && resultKind === 'approval'}
					{@const resumeUrl = signedResumeUrl(result['resume'], 'resume', window.location.href)}
					{@const cancelUrl = signedResumeUrl(result['cancel'], 'cancel', window.location.href)}
					{@const approvalHref = approvalPageHref(
						result['approvalPage'],
						window.location.href,
						resumeUrl
					)}
					<div class="flex flex-col gap-3 mt-2 mx-4">
						{#if resumeUrl && cancelUrl}
							<Button
								variant="accent"
								on:click={() =>
									fetch(resumeUrl, {
										method: 'POST',
										body: JSON.stringify({}),
										headers: { 'Content-Type': 'application/json' },
										credentials: resumeRequestCredentials(resumeUrl, window.location.href)
									})}
							>
								Resume</Button
							>
							<Button
								variant="default"
								destructive
								on:click={() =>
									fetch(cancelUrl, {
										credentials: resumeRequestCredentials(cancelUrl, window.location.href)
									})}>Cancel</Button
							>
						{/if}
						{#if approvalHref}
							<div class="center-center"
								><a rel="noreferrer" target="_blank" href={approvalHref}>Approval Page</a></div
							>
						{/if}
						{#if !(resumeUrl && cancelUrl) && !approvalHref}
							<span class="text-xs text-secondary"
								>Resume and Cancel buttons appear for the URLs returned by getResumeUrls(); return
								them unchanged.</span
							>
						{/if}
					</div>
				{:else if !forceJson && resultKind === 'materialized'}
					{@const m = parseMaterializedResult(result)}
					{#if m}
						<div class="flex flex-col gap-2 w-full">
							<div class="flex items-center gap-2 flex-wrap text-xs">
								<Database size={14} class="text-tertiary shrink-0" />
								<span class="font-mono text-emphasis break-all">{m.materialized}</span>
								{#if m.partition}
									<Badge color="blue">partition {m.partition}</Badge>
								{/if}
								{#if typeof m.rows === 'number'}
									<Badge color="green">
										{m.rows}
										{m.rows === 1 ? 'row' : 'rows'}{m.partition ? ' in partition' : ''}
									</Badge>
								{/if}
								{#if m.snapshot_id != null}
									<Badge color="gray">snapshot {m.snapshot_id}</Badge>
								{/if}
							</div>
							<Toggle
								class="flex"
								bind:checked={showMaterializedPreview}
								size="xs"
								options={{ right: 'Preview rows' }}
							/>
							{#if showMaterializedPreview}
								<div class="border rounded-md h-80 min-h-0 overflow-hidden">
									<!-- Dynamic: the DuckDB preview reaches ~450 modules (data table editor, low-code
									     components), and every page that shows a job result imports this file. -->
									{#await import('./assets/AssetGraph/DucklakeResultPreview.svelte') then DucklakeResultPreview}
										<DucklakeResultPreview.default
											assetUri={m.materialized}
											partition={m.partition}
											class="h-full"
										/>
									{/await}
								</div>
							{/if}
						</div>
					{/if}
				{:else if !forceJson && resultKind === 's3object'}
					{@const s3object = parseS3Object(result) as typeof result}
					<div class="h-full w-full pt-2">
						{#if typeof s3object?.s3 === 'string'}
							<!-- One card: the header, then the preview flush below a separator, as in the S3
							     file browser. -->
							<div class="rounded-md border bg-surface overflow-hidden">
								<div class="px-3 py-2">
									<S3ObjectHeader
										{s3object}
										{workspaceId}
										{appPath}
										onExplore={canExplore ? () => s3FileViewer?.open?.(s3object) : undefined}
										markdownSource={s3PreviewKind(s3object.s3) === 'markdown'
											? showsMarkdownSource(s3object)
											: undefined}
										onMarkdownSource={(source) => setMarkdownSource(s3object, source)}
									/>
								</div>
								{#if s3PreviewKind(s3object.s3)}
									<div class="border-t">
										{#key s3object.s3}
											{@render s3Preview(s3object)}
										{/key}
									</div>
								{/if}
							</div>
						{/if}
					</div>
				{:else if !forceJson && resultKind === 's3object-list'}
					<div class="h-full w-full pt-2">
						<div class="flex flex-col gap-2">
							<div class="rounded-md border bg-surface divide-y overflow-hidden">
								{#each result as _s3object, index}
									{@const s3object = parseS3Object(_s3object) as typeof _s3object}
									{@const kind = s3PreviewKind(s3object?.s3)}
									{@const collapsible = kind !== undefined && kind !== 'pdf'}
									{@const previewOpen = s3ListOpen.includes(index)}
									<div class="flex flex-col">
										<div class="px-3 py-2">
											<S3ObjectHeader
												{s3object}
												{workspaceId}
												{appPath}
												onExplore={canExplore ? () => s3FileViewer?.open?.(s3object) : undefined}
												previewOpen={collapsible ? previewOpen : undefined}
												onTogglePreview={() => toggleS3ListPreview(index)}
												markdownSource={kind === 'markdown' && previewOpen
													? showsMarkdownSource(s3object)
													: undefined}
												onMarkdownSource={(source) => setMarkdownSource(s3object, source)}
											/>
										</div>
										{#if kind !== undefined && (!collapsible || s3ListMounted.includes(index))}
											<div class="border-t" class:hidden={collapsible && !previewOpen}>
												{@render s3Preview(s3object)}
											</div>
										{/if}
									</div>
								{/each}
							</div>
						</div>
					</div>
				{:else if !forceJson && resultKind === 'aiagent'}
					{@const agentResult = parseAgentResult(result)}
					{#if agentResult}
						<AgentResultDisplay result={agentResult} {workspaceId} runKey={runKey ?? jobId}>
							{#snippet structuredOutput(output)}
								<DisplayResult
									noControls
									hideAsJson
									result={output}
									resultPath={null}
									{markupTrust}
									{filename}
									{disableExpand}
									{jobId}
									{nodeId}
									{workspaceId}
									{appPath}
									growVertical
								/>
							{/snippet}
						</AgentResultDisplay>
					{/if}
				{:else if !forceJson && resultKind === 'markdown'}
					<div class={markdownProse.sm}>
						<Markdown md={result?.md ?? result?.markdown} plugins={markdownPlugins} />
					</div>
				{:else if largeObject || hasBigInt}
					{#if result && typeof result === 'object' && 'file' in result}
						<div
							><a
								download={result.filename ?? result.file?.filename ?? 'windmill.file'}
								href="data:application/octet-stream;base64,{contentOrRootString(result.file)}"
								>Download</a
							>
						</div>
					{:else}
						{#if largeObject}
							{@const notSent = result === 'WINDMILL_TOO_BIG'}
							{@const info = tooBigInfo?.apiPath === resultApiPath ? tooBigInfo : undefined}
							{@const loaded = tooBigLoaded.apiPath === resultApiPath ? tooBigLoaded : undefined}
							{@const size = notSent ? info?.length : loadedResultBytes / 2}
							<!-- Not beside this component's own toolbar, whose download icon saves the same JSON. An
								external toolbar may have no download (the flow output picker's mock), so it keeps it. -->
							{@const toolbarDownloads =
								toolbarLocation === 'self' && customUi?.disableDownload !== true}
							{#snippet downloadJson(variant: 'default' | 'subtle')}
								{#if resultApiPath && shouldDownloadViaClient()}
									<Button
										onclick={() => downloadViaClient(resultApiPath!, resultDownloadName)}
										startIcon={{ icon: Download }}
										{variant}
										unifiedSize="sm"
									>
										Download JSON
									</Button>
								{:else}
									<Button
										href={resultDownloadHref}
										download={resultDownloadName}
										startIcon={{ icon: Download }}
										{variant}
										unifiedSize="sm"
									>
										Download JSON
									</Button>
								{/if}
							{/snippet}
							{#if notSent}
								<!-- One placeholder for any result over the limit: the elements of a `render_all`,
									or the whole result as one row. Loading draws it as a result under the limit. -->
								{@const parts = info?.parts ?? []}
								{@const count = info?.renderAll ? (info.itemCount ?? 0) : 0}
								{@const firstPage = Math.min(count, TOO_BIG_PAGE_SIZE)}
								{@const loadSize = info?.renderAll ? tooBigPageSize(info, 0, firstPage) : size}
								<div
									class="mt-2 mb-2 rounded-md border border-dashed px-4 py-6 flex flex-col items-center gap-4"
								>
									{#snippet partRows(rows: TooBigPart[])}
										{#each rows as part (part.path)}
											{@const Icon = part.imageKind ? FileImage : Braces}
											<li class="flex flex-row items-center gap-2 text-xs whitespace-nowrap">
												<Icon size={16} class="shrink-0 text-secondary" />
												<span class="font-medium text-emphasis"
													>{part.imageKind ? `${part.imageKind.toUpperCase()} image` : 'JSON'}</span
												>
												<span class="text-secondary">{formatSize(part.length)}</span>
											</li>
										{/each}
									{/snippet}
									<ul class="flex flex-col gap-1.5">
										{#if parts.length}
											{@render partRows(parts.slice(0, TOO_BIG_LISTED))}
											{#if Math.max(parts.length, count) > TOO_BIG_LISTED}
												{@const rest = parts.slice(TOO_BIG_LISTED)}
												{@const images = rest.filter((p) => p.imageKind).length}
												{@const json = rest.length - images}
												<!-- The shape lists the first 100 elements: the rest are only counted -->
												{@const unlisted = Math.max(
													0,
													count - Math.max(parts.length, TOO_BIG_LISTED)
												)}
												<li class="text-xs text-secondary pl-6">
													<MeltTooltip
														placement="bottom-start"
														class="underline decoration-dotted cursor-default"
														customBgClass="bg-surface-secondary w-56"
													>
														<!-- A fixed width: a box sized to its rows leaves no room for a scrollbar that
														takes width, which then wraps or scrolls them sideways -->
														+{[
															images ? `${images} ${images === 1 ? 'image' : 'images'}` : '',
															json ? `${json} JSON` : '',
															unlisted ? `${unlisted} more` : ''
														]
															.filter(Boolean)
															.join(', ')}
														{#snippet text()}
															<ul class="flex flex-col gap-1.5">
																{@render partRows(rest)}
															</ul>
														{/snippet}
													</MeltTooltip>
												</li>
											{/if}
										{:else}
											{@const Icon = tooBigFilename
												? FileText
												: info?.itemCount !== undefined
													? Brackets
													: Braces}
											<li class="flex flex-row items-center gap-2 text-xs whitespace-nowrap">
												<Icon size={16} class="shrink-0 text-secondary" />
												<span class="font-medium text-emphasis"
													>{tooBigFilename ??
														(info?.itemCount !== undefined
															? `List of ${info.itemCount} ${info.itemCount === 1 ? 'item' : 'items'}`
															: 'JSON')}</span
												>
												{#if size}
													<span class="text-secondary">{formatSize(size)}</span>
												{/if}
											</li>
										{/if}
									</ul>
									<div class="flex flex-row flex-wrap justify-center gap-2">
										<Button
											variant="default"
											unifiedSize="sm"
											disabled={!resultApiPath || loaded?.loading}
											startIcon={{ icon: loaded?.loading ? Loader2 : Eye }}
											onclick={() => {
												if (!resultApiPath) return
												loadTooBig(resultApiPath, info)
											}}
										>
											{count > TOO_BIG_PAGE_SIZE
												? `Load first ${TOO_BIG_PAGE_SIZE}`
												: count > 1
													? 'Load all'
													: 'Load'}{loadSize ? ` (${formatSize(loadSize)})` : ''}
										</Button>
										{#if tooBigFilename && resultApiPath}
											<Button
												onclick={() => downloadTooBigFile(resultApiPath!, tooBigFilename!)}
												disabled={downloadingTooBigFile}
												startIcon={{ icon: Download }}
												variant="subtle"
												unifiedSize="sm"
											>
												Download
											</Button>
										{/if}
										{#if !toolbarDownloads}
											{@render downloadJson('subtle')}
										{/if}
									</div>
									<span class="text-2xs text-secondary">
										Over the 90 KB display limit
										<Tooltip
											small
											documentationLink="https://www.windmill.dev/docs/core_concepts/persistent_storage#object-storage-for-large-data-s3-r2-minio-azure-blob"
										>
											Results over 90 KB are kept with the job but not loaded with it, so they
											appear here only after you click Load.
											<br /><br />
											For large outputs such as images, files or big tables, we recommend workspace object
											storage (S3): write the file there and return
											<code>{'{ "s3": "path/to/key" }'}</code>. The job then stores only the path,
											and the file is previewed right away, by type, with no Load step.
										</Tooltip>
									</span>
								</div>
							{:else}
								<!-- Over DISPLAY_MAX_SIZE, a table, chart or document is drawn as this JSON tree
								instead; the note says why. -->
								<div class="text-2xs text-secondary mb-2">
									Shown as JSON: over 50,000 characters
									<Tooltip
										small
										documentationLink="https://www.windmill.dev/docs/core_concepts/persistent_storage#object-storage-for-large-data-s3-r2-minio-azure-blob"
									>
										Results over 50,000 characters are shown as JSON rather than as a table, chart
										or document.
										<br /><br />
										For large outputs, we recommend workspace object storage (S3): write the file there
										and return <code>{'{ "s3": "path/to/key" }'}</code>, and the file is previewed
										by type.
									</Tooltip>
								</div>
							{/if}
							{#if !notSent && (download_as_csv || !toolbarDownloads)}
								<div class="flex flex-row gap-2 mb-2">
									{#if download_as_csv}
										<Button
											onclick={() =>
												downloadBlob(
													new Blob([convertJsonToCsv(result)], {
														type: 'text/csv;charset=utf-8;'
													}),
													'data.csv'
												)}
											startIcon={{ icon: Download }}
											variant="default"
											unifiedSize="sm"
										>
											Download CSV
										</Button>
									{/if}
									{#if !toolbarDownloads}
										{@render downloadJson('subtle')}
									{/if}
								</div>
							{/if}
						{/if}
						{#if result && result != 'WINDMILL_TOO_BIG'}
							<ObjectViewer json={result} wideRows />
						{/if}
					{/if}
				{:else if typeof result === 'string' && result.length > 0}
					<pre class="text-sm">{result}</pre>{#if !noControls}<div class="flex">
							<Button
								on:click={() => copyToClipboard(result)}
								variant="subtle"
								unifiedSize="sm"
								endIcon={{ icon: ClipboardCopy }}
							></Button>
						</div>
					{/if}
				{:else}
					<Highlight
						class={twMerge(forceJson ? 'pt-1' : 'h-full w-full', '!bg-surface-primary')}
						language={json}
						code={toJsonStr(result).replace(/\\n/g, '\n')}
					/>
				{/if}
			</div>
		{:else if typeof result === 'string' && resultKind === 'plain'}
			<div class="h-full text-xs">
				<pre>{result}</pre>
				{#if !noControls}
					<div class="flex">
						<Button
							on:click={() => copyToClipboard(result)}
							variant="subtle"
							unifiedSize="md"
							endIcon={{ icon: ClipboardCopy }}
						></Button>
					</div>
				{/if}
			</div>
		{:else}
			<div class="text-primary text-xs">No result: {toJsonStr(result)}</div>
		{/if}
	</div>
{/if}

<!-- Outside the result kinds above, so a `render_all` can expand too -->
{#if !disableExpand && !noControls}
	<Drawer bind:this={jsonViewer} bind:open={drawerOpen} size="900px">
		<DrawerContent title="Expanded Result" on:close={jsonViewer.closeDrawer}>
			{#snippet actions()}
				{#if customUi?.disableDownload !== true}
					{#if resultApiPath && shouldDownloadViaClient()}
						<Button
							on:click={() => downloadViaClient(resultApiPath!, resultDownloadName)}
							startIcon={{ icon: Download }}
							variant="subtle"
							unifiedSize="md"
						>
							Download
						</Button>
					{:else}
						<Button
							download={resultDownloadName}
							href={resultDownloadHref}
							startIcon={{ icon: Download }}
							variant="subtle"
							unifiedSize="md"
						>
							Download
						</Button>
					{/if}
				{/if}
				<Button
					on:click={() => copyToClipboard(toJsonStr(result))}
					variant="subtle"
					unifiedSize="md"
					startIcon={{
						icon: ClipboardCopy
					}}
				>
					Copy to clipboard
				</Button>
			{/snippet}
			<DisplayResult
				{noControls}
				{result}
				{resultPath}
				{markupTrust}
				{filename}
				{jobId}
				{nodeId}
				{workspaceId}
				{appPath}
				{hideAsJson}
				{forceJson}
				disableExpand={true}
			/>
		</DrawerContent>
	</Drawer>

	<Portal name="s3filepicker">
		<S3FilePicker bind:this={s3FileViewer} readOnlyMode={true} />
	</Portal>
{/if}
