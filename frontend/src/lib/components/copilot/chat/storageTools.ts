import { z } from 'zod'
import { createToolDef } from './shared'
import { NONE, type SessionTool } from './sessionCapabilities'
import { runOnServer } from './global/backendSessionTools'
import { sessionModel } from './global/sessionModel'
import { modelReadsPdfs, modelSupportsVision } from '../modelConfig'
import { normalizeImageDataUrl } from './imageUtils'
import type { GlobalToolHelpers } from './global/core'

/**
 * The workspace's object storage (its large file storage and secondary storages), through the
 * endpoints of the S3 file browser, so the session sees and changes exactly what the user could
 * there. Run on the server, as every GLOBAL tool is, so MCP clients get the same tools.
 */

const storageArg = z
	.string()
	.optional()
	.describe(
		"Name of a secondary storage, as list_s3_files returns them in `storages`. Omit for the workspace's primary storage."
	)

const listS3FilesSchema = z.object({
	storage: storageArg,
	prefix: z
		.string()
		.optional()
		.describe('Folder to list, e.g. `charts/` or `charts/2026/`. Omit for the root.'),
	page_token: z
		.string()
		.optional()
		.describe('The `next_page_token` of a previous call, for the rest of the same folder.'),
	max_keys: z
		.number()
		.int()
		.min(1)
		.max(500)
		.optional()
		.describe('Max number of folders and files to return. Defaults to 100.')
})

const s3KeyArg = z
	.string()
	.describe('Key of the file, as list_s3_files returns it in `s3`, e.g. `charts/sales.csv`.')

const readS3FileSchema = z.object({
	s3: s3KeyArg,
	storage: storageArg,
	pages: z
		.union([z.string(), z.number().int().min(1)])
		.optional()
		.describe(
			'PDF only: the pages to read, such as `"3"`, `"3-7"` or `"8-"`; at most 20 per call. Defaults to the first pages.'
		),
	open_in_preview: z
		.boolean()
		.optional()
		.describe(
			"Also open the file in the side panel next to the chat. Only when the user asks to open or display the file itself: reading it to answer a question about it does not. Only Windmill's own chat has that panel; elsewhere the result's `link` opens the file."
		)
})
const queryS3TableSchema = z.object({
	s3: s3KeyArg,
	storage: storageArg,
	columns: z
		.array(z.string())
		.optional()
		.describe('Columns to return, in this order. Omit for every column.'),
	search: z
		.string()
		.optional()
		.describe('Keep the rows where any column contains this text, ignoring case.'),
	filters: z
		.record(z.string(), z.union([z.string(), z.number(), z.boolean()]))
		.optional()
		.describe(
			'Keep the rows that match every filter, by column name. A number column takes a number or a comparison such as `">=10"` or `"!=0"`; a date or timestamp column takes a comparison such as `">=2024-07-01"`; a boolean column takes true or false; any other column, and a date without a comparison, takes a substring, matched ignoring case, or `"=value"` for an exact match.'
		),
	sort: z
		.object({ column: z.string(), desc: z.boolean().optional() })
		.optional()
		.describe(
			'Sort the matching rows by one column, ascending unless `desc` is true. Without it, they come in file order, or sorted by the first column when you filter or search.'
		),
	offset: z
		.number()
		.int()
		.min(0)
		.optional()
		.describe(
			'Matching rows to skip: pass `more.offset` from the previous call for the next page.'
		),
	limit: z
		.number()
		.int()
		.min(1)
		.max(500)
		.optional()
		.describe('Max number of rows to return. Defaults to 50.'),
	count: z
		.boolean()
		.optional()
		.describe('Also return `matching_rows`, the number of rows that match.'),
	csv_separator: z
		.string()
		.optional()
		.describe('Column separator of a CSV or TSV file. Detected when omitted.'),
	csv_has_header: z
		.boolean()
		.optional()
		.describe('Whether the first line of a CSV or TSV file names the columns. Defaults to true.')
})
const deleteS3FileSchema = z.object({ s3: s3KeyArg, storage: storageArg })
const moveS3FileSchema = z.object({
	s3: s3KeyArg,
	dest_s3: z.string().describe('New key of the file, in the same storage.'),
	storage: storageArg
})

const listS3FilesToolDef = createToolDef(
	listS3FilesSchema,
	'list_s3_files',
	"List one folder of the workspace's object storage (S3, Azure Blob or GCS): its subfolders, and its files with size and last modified time. Call again with a subfolder as `prefix` to go deeper, and with `next_page_token` for the rest of a long folder. A call at the root also returns `storages`, the names of the workspace's secondary storages. Each file is an S3 object `{ s3, storage? }`, the shape a script or flow takes as an S3 file input. Only what the user may list is returned, as in the workspace's S3 file browser."
)
const readS3FileToolDef = createToolDef(
	readS3FileSchema,
	'read_s3_file',
	"Read a file in the workspace's object storage: its size and last modified time, and a preview of its content: the start of a text or JSON file, the columns, their types and the first 50 rows of a CSV, TSV, NDJSON or Parquet file, or the image itself for a png, jpeg, gif or webp of up to 30 MB, which you then see (one past 3.75 MB or 8000 px comes as a smaller JPEG copy). A PDF of up to 30 MB returns its page count and the text of up to 20 pages, cut at a page within the result's size; the `note` gives the `pages` that read the next ones. When you read PDFs, those pages also come as a document, which shows a scan or a chart the text leaves out. Other files return their metadata only."
)
const queryS3TableToolDef = createToolDef(
	queryS3TableSchema,
	'query_s3_table',
	"Rows of a table file in the workspace's object storage: CSV, TSV, Parquet, or newline-delimited JSON (.jsonl, .ndjson). The server filters, searches, sorts and pages, so filter here rather than reading rows to find a value. Returns the columns and their types, the rows as objects, and `more` with the offset of the next page when more rows match."
)
const deleteS3FileToolDef = createToolDef(
	deleteS3FileSchema,
	'delete_s3_file',
	"Delete one file from the workspace's object storage. It cannot be undone: call it only when the user asked for that file to be deleted."
)
const moveS3FileToolDef = createToolDef(
	moveS3FileSchema,
	'move_s3_file',
	"Move or rename one file within one storage of the workspace's object storage: it is copied to `dest_s3`, then the original is deleted. A file already at `dest_s3` is replaced."
)

function storageLabel(storage: string | undefined) {
	return storage ? ` in ${storage}` : ''
}

/** The workspace object storage tools, for registration in global mode. */
export function getStorageTools(): SessionTool<{}>[] {
	return [
		{
			requires: NONE,
			def: listS3FilesToolDef,
			planModeSafe: true,
			lookup: true,
			showDetails: true,
			fn: async ({ args, workspace, toolId, toolCallbacks }) => {
				const { prefix, storage } = listS3FilesSchema.parse(args)
				const where = (prefix || 'the root') + storageLabel(storage)
				toolCallbacks.setToolStatus(toolId, { content: `Listing ${where}...` })
				const { text } = await runOnServer('list_s3_files', workspace, args)
				const listed = JSON.parse(text)
				toolCallbacks.setToolStatus(toolId, {
					content: `Listed ${listed.folders.length} folder(s), ${listed.files.length} file(s) in ${where}`,
					result: listed
				})
				return text
			}
		},
		{
			requires: NONE,
			def: readS3FileToolDef,
			planModeSafe: true,
			lookup: true,
			showDetails: true,
			fn: async ({ args, workspace, toolId, toolCallbacks, helpers }) => {
				const parsed = readS3FileSchema.parse(args)
				toolCallbacks.setToolStatus(toolId, {
					content: `Reading ${parsed.s3}${storageLabel(parsed.storage)}...`
				})
				const model = sessionModel(helpers)
				const response = await runOnServer('read_s3_file', workspace, args, {
					reads_images: !model || modelSupportsVision(model.provider, model.model),
					pdf_documents: !!model && modelReadsPdfs(model.provider, model.model)
				})
				const result = JSON.parse(response.text)
				// The server's S3 object: the primary storage has no `storage`, however the call named it.
				const file = { s3: result.s3, ...(result.storage ? { storage: result.storage } : {}) }
				const label = `${file.s3}${storageLabel(file.storage)}`
				const sent = response.images?.[0]
				const image =
					sent &&
					(await normalizeImageDataUrl(`data:${sent.mime_type};base64,${sent.data}`).catch(
						() => undefined
					))
				const caption = `${label}, as read_s3_file returned it:`
				if (image) {
					toolCallbacks.attachToolImage?.(toolId, { image, caption })
				} else if (sent) {
					result.image = 'not attached: it could not be decoded'
				}
				for (const document of response.documents ?? []) {
					toolCallbacks.attachToolImage?.(toolId, {
						document: { name: document.name, data: document.data },
						caption
					})
					result.document = 'attached in the following message'
				}
				const openS3File = (helpers as GlobalToolHelpers | undefined)?.openS3File
				if (parsed.open_in_preview) {
					openS3File?.(file)
					result.side_panel = openS3File
						? 'opened: the user now sees the file next to the chat'
						: 'this chat has no side panel'
				}
				toolCallbacks.setToolStatus(toolId, {
					content: `Read ${label}`,
					result,
					s3File: file,
					...(image ? { imageUrl: image.dataUrl } : {})
				})
				return JSON.stringify(result, null, 2)
			}
		},
		{
			requires: NONE,
			def: queryS3TableToolDef,
			planModeSafe: true,
			lookup: true,
			showDetails: true,
			fn: async ({ args, workspace, toolId, toolCallbacks }) => {
				const parsed = queryS3TableSchema.parse(args)
				const storage = parsed.storage === '_default_' ? undefined : parsed.storage || undefined
				const name = `${parsed.s3}${storageLabel(storage)}`
				toolCallbacks.setToolStatus(toolId, { content: `Querying ${name}...` })
				const { text } = await runOnServer('query_s3_table', workspace, args)
				const result = JSON.parse(text)
				const rows = `${result.rows.length} row(s)`
				const total = result.matching_rows != null ? ` of ${result.matching_rows}` : ''
				const selected = parsed.search || Object.keys(parsed.filters ?? {}).length > 0
				toolCallbacks.setToolStatus(toolId, {
					content: `Queried ${name}: ${rows}${total}${selected ? ' matching' : ''}`,
					result,
					s3File: { s3: parsed.s3, ...(storage ? { storage } : {}) }
				})
				return text
			}
		},
		{
			requires: NONE,
			def: deleteS3FileToolDef,
			requiresConfirmation: true,
			confirmAction: 'delete',
			confirmationMessage: (args: any) =>
				`Delete ${args?.s3 ?? 'file'}${storageLabel(args?.storage)} from object storage`,
			queuedLabel: (args) => `Delete ${args?.s3 ?? 'file'}`,
			fn: async ({ args, workspace, toolId, toolCallbacks }) => {
				const { s3, storage } = deleteS3FileSchema.parse(args)
				toolCallbacks.setToolStatus(toolId, { content: `Deleting ${s3}...` })
				const { text } = await runOnServer('delete_s3_file', workspace, args)
				toolCallbacks.setToolStatus(toolId, { content: `Deleted ${s3}${storageLabel(storage)}` })
				return text
			}
		},
		{
			requires: NONE,
			def: moveS3FileToolDef,
			requiresConfirmation: true,
			confirmAction: 'apply',
			confirmationMessage: (args: any) =>
				`Move ${args?.s3 ?? 'file'} to ${args?.dest_s3 ?? '…'}${storageLabel(args?.storage)}`,
			queuedLabel: (args) => `Move ${args?.s3 ?? 'file'}`,
			fn: async ({ args, workspace, toolId, toolCallbacks }) => {
				const { s3, dest_s3 } = moveS3FileSchema.parse(args)
				toolCallbacks.setToolStatus(toolId, { content: `Moving ${s3}...` })
				const { text } = await runOnServer('move_s3_file', workspace, args)
				toolCallbacks.setToolStatus(toolId, { content: `Moved ${s3} to ${dest_s3}` })
				return text
			}
		}
	]
}
