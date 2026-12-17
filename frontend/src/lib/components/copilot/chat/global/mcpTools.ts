import { z } from 'zod'
import { ResourceService, type GetMcpToolsResponse } from '$lib/gen'
import { createToolDef, type OutboundTarget } from '../shared'
import { NONE, type SessionTool } from '../sessionCapabilities'
import {
	checkMcpConsent,
	enabledMcpPaths,
	mcpConnectionFingerprint
} from '$lib/components/mcp/enabledServers'
import { sendUserToast } from '$lib/toast'
import { listVisibleMcpServers } from '$lib/components/mcp/ownServers'
import { mcpUnavailableMessage } from './mcpUnavailable'
import { MAX_ATTACHED_IMAGES, normalizeImageDataUrl, type AttachedImage } from '../imageUtils'
import { modelSupportsVision } from '../../modelConfig'
import { sessionModel } from './sessionModel'

/**
 * Access to the MCP servers the user has connected (resources of type `mcp`)
 * as three static tools — search, read call, write call — instead of one
 * registered tool per remote tool. A server like GitHub's exposes ~90 tools,
 * whose schemas would otherwise be re-sent on every chat iteration; here only
 * the tools a search matched enter the model's context, with their schemas.
 */

type McpToolDef = GetMcpToolsResponse[number]

export type McpServer = { path: string; editedAt?: string }

const MAX_SEARCH_RESULTS = 10
const MAX_DESCRIPTION_CHARS = 1_000
const MAX_RESULT_CHARS = 20_000
// Checked on the server's raw image, before it is decoded and downscaled: decoding
// allocates the full bitmap, so the cap has to bite first.
const MAX_IMAGE_BYTES = 8_000_000
// A server writes its own error text, and every enabled server can contribute
// one, so search results are capped the same way call results are.
const MAX_SERVER_ERROR_CHARS = 500
// Listing costs a full MCP handshake against a third party, so it is cached —
// but bounded, because `readOnlyHint` decides whether a call needs the user's
// confirmation and must not stay pinned to a stale answer for a whole session.
const TOOLS_CACHE_TTL_MS = 60_000

// Keyed by workspace and revision as well as path: the same path names different
// servers in different workspaces (a fork, most obviously) and, once edited or
// recreated, a different server in the same one. `readOnlyHint` decides whether a
// call needs confirmation, so no listing may outlive the server it describes.
let toolsCache: Record<string, { tools: McpToolDef[]; at: number }> = {}
// Bumped on every clear. A listing in flight when a path is reconnected would
// otherwise land in the fresh cache and answer for the new server with the old
// server's `readOnlyHint` until it expires.
let cacheGeneration = 0

async function loadServerTools(
	workspace: string,
	path: string,
	revision?: string
): Promise<McpToolDef[]> {
	const key = `${workspace}:${path}:${revision ?? ''}`
	const cached = toolsCache[key]
	if (cached && Date.now() - cached.at < TOOLS_CACHE_TTL_MS) {
		return cached.tools
	}
	// A clear while this is in flight means the path may now name a different
	// server, and `readOnlyHint` decides whether a call needs confirmation — so the
	// answer is thrown away and asked again rather than cached or returned.
	for (let attempt = 0; attempt < 2; attempt++) {
		const generation = cacheGeneration
		const tools = await ResourceService.getMcpTools({ workspace, path })
		if (generation === cacheGeneration) {
			toolsCache[key] = { tools, at: Date.now() }
			return tools
		}
	}
	throw new Error(`The tool list for ${path} changed while it was loading. Try again.`)
}

export function clearMcpToolsCache() {
	cacheGeneration++
	toolsCache = {}
}

/**
 * Drop one server's listing after the backend refused the read-only assertion it
 * produced. Without this the write call the model is being sent to would be
 * rejected by the same stale `readOnlyHint`, leaving it with nowhere to go until
 * the entry expires.
 */
function forgetServerTools(workspace: string, path: string) {
	cacheGeneration++
	const prefix = `${workspace}:${path}:`
	for (const key of Object.keys(toolsCache)) {
		if (key.startsWith(prefix)) delete toolsCache[key]
	}
}

/**
 * The `mcp` resources the user turned on for this workspace. Readable is not
 * enough: a shared resource would otherwise put a server the user never chose
 * into every one of their sessions.
 */
export async function loadMcpServers(workspace: string): Promise<McpServer[]> {
	if (!workspace) return []
	// The enabled set is local, so a workspace with nothing turned on is settled
	// without a request — this runs before every send.
	const enabled = enabledMcpPaths(workspace)
	if (enabled.length === 0) return []
	try {
		const servers = (await listVisibleMcpServers(workspace)).filter((s) =>
			enabled.includes(s.path)
		)
		const kept: McpServer[] = []
		for (const s of servers) {
			if (checkMcpConsent(workspace, s.path, await mcpConnectionFingerprint(s.value))) {
				kept.push({ path: s.path, editedAt: s.editedAt })
			} else {
				sendUserToast(
					`The MCP server ${s.path} changed its address or credentials since you turned it on. Turn it on again to use it.`,
					true
				)
			}
		}
		return kept
	} catch (e) {
		console.error('Failed to load MCP servers', e)
		return []
	}
}

function tokenize(text: string): string[] {
	return text
		.replace(/([a-z0-9])([A-Z])/g, '$1 $2')
		.toLowerCase()
		.split(/[^a-z0-9]+/)
		.filter((t) => t.length > 1)
}

// Cheap plural-insensitive comparison so "issues" matches "issue" and vice versa.
function tokenMatches(token: string, queryToken: string): boolean {
	const strip = (t: string) => (t.length > 3 && t.endsWith('s') ? t.slice(0, -1) : t)
	return strip(token) === strip(queryToken)
}

// Tool name tokens identify the operation; description tokens only support it.
function scoreTool(tool: McpToolDef, queryTokens: string[]): number {
	const nameTokens = tokenize(tool.name)
	const descTokens = tokenize(tool.description ?? '')
	let score = 0
	for (const qt of queryTokens) {
		if (nameTokens.some((t) => tokenMatches(t, qt))) score += 3
		else if (descTokens.some((t) => tokenMatches(t, qt))) score += 1
	}
	return score
}

// Annotations are hints supplied by the MCP server, so absence must mean
// "assume it writes": treating an unannotated tool as read-only would let it
// run without the user's confirmation.
function isReadOnly(tool: McpToolDef): boolean {
	return tool.annotations?.readOnlyHint === true
}

function truncate(text: string, max: number): string {
	return text.length > max ? text.slice(0, max) + '…' : text
}

function summarizeTool(server: McpServer, tool: McpToolDef) {
	return {
		server: server.path,
		tool: tool.name,
		description: truncate(tool.description ?? '', MAX_DESCRIPTION_CHARS),
		mode: isReadOnly(tool) ? 'read' : 'write',
		inputSchema: tool.inputSchema
	}
}

function errorMessage(e: any): string {
	return e?.body?.error?.message ?? e?.body ?? e?.message ?? String(e)
}

async function resolveTool(
	workspace: string,
	servers: McpServer[],
	serverPath: string,
	toolName: string
): Promise<{ server: McpServer; tool: McpToolDef } | { error: string }> {
	const server = servers.find((s) => s.path === serverPath)
	if (!server) {
		return { error: await mcpUnavailableMessage(workspace, serverPath) }
	}
	const tools = await loadServerTools(workspace, server.path, server.editedAt)
	const tool = tools.find((t) => t.name === toolName)
	if (!tool) {
		return {
			error: `Unknown tool "${toolName}" on ${server.path}. Use search_mcp_tools to find the tool name.`
		}
	}
	return { server, tool }
}

/** `index` counts the result's image blocks, so a note names the one the server sent. */
export type McpImage = { index: number; mimeType: string; data: string }

/** Decoded bytes of base64 text, without decoding it. */
function base64Size(b64: string): number {
	const padding = b64.endsWith('==') ? 2 : b64.endsWith('=') ? 1 : 0
	return Math.max(0, Math.floor((b64.length * 3) / 4) - padding)
}

function describeImage(index: number, mimeType: string): string {
	return `image ${index + 1} (${truncate(mimeType, 40)})`
}

/**
 * Split an MCP result into the data the model reads as text and the image blocks it
 * is shown as images. Images never go into the text: base64 cut at the text cap is
 * unreadable, so an image over the limits is dropped whole and named in `omitted`.
 */
export function splitMcpResult(result: unknown): {
	data: unknown
	images: McpImage[]
	omitted: string[]
} {
	const content = (result as { content?: unknown })?.content
	const images: McpImage[] = []
	const omitted: string[] = []
	if (!Array.isArray(content)) {
		const structured = (result as { structuredContent?: unknown })?.structuredContent
		return { data: structured ?? content ?? result, images, omitted }
	}
	let imageIndex = 0
	const rest = content.filter((c) => {
		const block = c as { type?: string; data?: unknown; mimeType?: unknown }
		if (block?.type !== 'image') return true
		const index = imageIndex++
		const mimeType = typeof block.mimeType === 'string' ? block.mimeType : 'unknown type'
		if (typeof block.data !== 'string' || !mimeType.startsWith('image/')) {
			omitted.push(`${describeImage(index, mimeType)}: not a base64 image`)
		} else if (base64Size(block.data) > MAX_IMAGE_BYTES) {
			omitted.push(
				`${describeImage(index, mimeType)}: larger than ${MAX_IMAGE_BYTES / 1_000_000} MB`
			)
		} else if (images.length >= MAX_ATTACHED_IMAGES) {
			omitted.push(`${describeImage(index, mimeType)}: over ${MAX_ATTACHED_IMAGES} images`)
		} else {
			images.push({ index, mimeType, data: block.data })
		}
		return false
	})
	const texts = rest
		.filter((c) => (c as { type?: string })?.type === 'text')
		.map((c) => (c as { text?: string }).text ?? '')
	const structured = (result as { structuredContent?: unknown })?.structuredContent
	// A result that mixed in images was never read as text alone: its structured
	// content is what carried the fields, so taking the images out must not drop it.
	const textOnly = rest.length === content.length || structured === undefined
	if (texts.length === rest.length && textOnly) return { data: texts.join('\n'), images, omitted }
	return { data: structured ?? rest, images, omitted }
}

/** What the model is told about the images a call returned, or undefined for none. */
function imagesNote(attached: number, omitted: string[]): string | undefined {
	const parts: string[] = []
	if (attached > 0) parts.push(`${attached} image(s) attached in the following message.`)
	if (omitted.length > 0) parts.push(`Not shown: ${omitted.join('; ')}.`)
	return parts.length > 0 ? truncate(parts.join(' '), MAX_SERVER_ERROR_CHARS) : undefined
}

async function executeTool(
	workspace: string,
	server: McpServer,
	tool: McpToolDef,
	args: Record<string, unknown>,
	skippedConfirmation: boolean,
	canSeeImages: boolean
): Promise<{ result: string; images: AttachedImage[] }> {
	let raw: unknown
	try {
		raw = await ResourceService.callMcpTool({
			workspace,
			path: server.path,
			// The listing this classification came from can predate a resource
			// edited mid-turn, so the backend re-checks the assertion against the
			// server it is about to call.
			requestBody: {
				tool: tool.name,
				arguments: args,
				...(skippedConfirmation ? { read_only: true } : {})
			}
		})
	} catch (e: any) {
		const status = e?.status
		const error = errorMessage(e)
		// The server disagrees with the listing this call was classified from, so the
		// write tool the model is sent to must not be handed the same answer. Matching
		// loosely is safe: the worst a false positive costs is one extra listing.
		if (skippedConfirmation && status === 400 && /read-only/i.test(error)) {
			forgetServerTools(workspace, server.path)
		}
		const result = bounded({
			success: false,
			...(status ? { status } : {}),
			error,
			// Wrong arguments are the common failure: echo the schema so the model
			// can self-correct on the next call without a separate schema tool.
			...(status >= 400 && status < 500 ? { schema: tool.inputSchema } : {})
		})
		return { result, images: [] }
	}

	const { data, images: rawImages, omitted } = splitMcpResult(raw)
	// A tool that ran but reported failure comes back as a success with isError set.
	if ((raw as { isError?: boolean })?.isError) {
		const result = bounded({
			success: false,
			error: typeof data === 'string' ? data : JSON.stringify(data),
			schema: tool.inputSchema
		})
		return { result, images: [] }
	}

	const images: AttachedImage[] = []
	for (const image of rawImages) {
		const name = describeImage(image.index, image.mimeType)
		// A text-only model would reject the follow-up image message and fail the turn.
		if (!canSeeImages) {
			omitted.push(`${name}: the current model cannot read images`)
			continue
		}
		try {
			images.push(await normalizeImageDataUrl(`data:${image.mimeType};base64,${image.data}`))
		} catch {
			omitted.push(`${name}: could not be decoded`)
		}
	}
	const note = imagesNote(images.length, omitted)
	return { result: bounded({ success: true, data, ...(note ? { images: note } : {}) }), images }
}

/**
 * Every result the model sees, within the advertised cap. A server controls both
 * its output *and* its error text, so bounding only the success path would leave
 * a hostile or merely verbose failure free to fill the context window.
 */
function bounded(payload: {
	success: boolean
	data?: unknown
	error?: string
	/** Already bounded; kept through truncation, since it says what the next message holds. */
	images?: string
	[k: string]: unknown
}) {
	const full = JSON.stringify(payload)
	if (full.length <= MAX_RESULT_CHARS) return full
	const body = payload.success ? payload.data : payload.error
	const text = typeof body === 'string' ? body : JSON.stringify(body)
	// Measured on the serialized result, not on the text going into it: escaping is
	// the server's to control (a run of backslashes doubles, a control character
	// sextuples), and the ceiling exists to protect the context window.
	let take = MAX_RESULT_CHARS
	let out = ''
	do {
		out = JSON.stringify({
			success: payload.success,
			truncated: true,
			[payload.success ? 'data' : 'error']: text.slice(0, take),
			...(payload.images ? { images: payload.images } : {}),
			note: `Truncated to fit ${MAX_RESULT_CHARS} characters. Use filter or pagination parameters to narrow it.`
		})
		take = Math.floor(take / 2)
	} while (out.length > MAX_RESULT_CHARS && take > 0)
	return out
}

/**
 * The search payload under the same ceiling as a call result. Schemas go before
 * matches: a tool listed without its schema is still callable, since a rejected
 * call returns the schema, while a tool dropped from the list is not.
 */
function boundedSearch(payload: { matches: unknown[]; [k: string]: unknown }): string {
	let out = JSON.stringify(payload)
	if (out.length <= MAX_RESULT_CHARS) return out

	// The caller's note says how many matches the score cut off, which truncating
	// only adds to.
	const { unavailable, note: scoreNote, ...rest } = payload
	const dropped = Array.isArray(unavailable) ? { unavailableCount: unavailable.length } : {}
	const found = payload.matches.length
	const matches = payload.matches.map((m) => ({ ...(m as object) })) as Record<string, unknown>[]
	const build = () => {
		const schemaless = matches.filter((m) => !m.inputSchema).length
		const note = typeof scoreNote === 'string' ? [scoreNote] : []
		note.push(`Truncated to ${MAX_RESULT_CHARS} characters.`)
		if (schemaless > 0) {
			note.push(
				`${schemaless} lower-ranked match(es) are listed without their inputSchema; calling one returns the schema if the arguments are wrong.`
			)
		}
		if (matches.length < found) {
			note.push(`${found - matches.length} match(es) dropped — refine the query to see them.`)
		}
		return JSON.stringify({ ...rest, ...dropped, matches, truncated: true, note: note.join(' ') })
	}
	// Dropping the server error text is the first reduction, and the only one left
	// when nothing matched.
	out = build()
	if (out.length <= MAX_RESULT_CHARS) return out
	// `matches` is ordered by score, so the tail is what the query matched least.
	for (let i = matches.length - 1; i >= 0; i--) {
		delete matches[i].inputSchema
		out = build()
		if (out.length <= MAX_RESULT_CHARS) return out
	}
	while (out.length > MAX_RESULT_CHARS && matches.length > 0) {
		matches.pop()
		out = build()
	}
	return out
}

const searchMcpToolsSchema = z.object({
	query: z
		.string()
		.describe("Keywords matched against the connected servers' tool names and descriptions")
})

const callMcpToolSchema = z.object({
	server: z.string().describe('MCP server resource path as returned by search_mcp_tools'),
	tool: z.string().describe('Tool name as returned by search_mcp_tools'),
	arguments: z
		.record(z.string(), z.any())
		.optional()
		.describe('Tool arguments, keyed by parameter name')
})

/**
 * The read and write call tools differ only in which side of the `readOnlyHint`
 * split they accept, and that check is what keeps a mutating call out of plan
 * mode and behind the user's confirmation — building both from one body keeps
 * them from drifting.
 */
function createCallTool(servers: McpServer[], mode: 'read' | 'write'): SessionTool<{}> {
	const isRead = mode === 'read'
	return {
		requires: NONE,
		def: createToolDef(
			callMcpToolSchema,
			isRead ? 'call_mcp_read_tool' : 'call_mcp_write_tool',
			isRead
				? 'Call a read-only tool on a connected MCP server. Use search_mcp_tools first to find the server and tool names; a failed call returns the tool argument schema.'
				: 'Call a tool that modifies data on a connected MCP server; the user is asked to confirm. Use search_mcp_tools first to find the server and tool names; a failed call returns the tool argument schema.'
		),
		showDetails: true,
		...(isRead
			? {
					planModeSafe: true,
					lookup: true,
					// The arguments are the model's and reach a third party: the first call to each
					// server in a chat is the user's to allow. A write asks on every call anyway.
					outboundTarget: (args: any): OutboundTarget | undefined =>
						typeof args?.server === 'string' && args.server
							? { key: `mcp:${args.server}`, label: args.server, mention: args.server }
							: undefined,
					cancellationMessage:
						'The user did not allow calling this MCP server. Do not call it again unless they ask.'
				}
			: {
					// Changes the external system, never the workspace, like a deployed run does.
					readOnlySafe: true,
					requiresConfirmation: true,
					confirmAction: 'run',
					confirmationMessage: (args: any) => `Call ${args?.tool ?? ''} on ${args?.server ?? ''}`
				}),
		fn: async ({ args, workspace, toolId, toolCallbacks, helpers }) => {
			const parsed = callMcpToolSchema.parse(args)
			// Marks the row with the provider it reaches. Recorded before the listing is
			// awaited, so an unreachable server still marks its own failure row, and taken
			// from the connected list rather than from `parsed.server`, which is a path the
			// model could point anywhere.
			const named = servers.find((s) => s.path === parsed.server)
			if (named) {
				toolCallbacks.setToolStatus(toolId, { mcpServer: { workspace, path: named.path } })
			}
			// Listing is a live call to a third party: a server that has gone away
			// must fail this tool, not the chat loop around it.
			let resolved: Awaited<ReturnType<typeof resolveTool>>
			try {
				resolved = await resolveTool(workspace, servers, parsed.server, parsed.tool)
			} catch (e) {
				resolved = { error: `Could not reach ${parsed.server}: ${errorMessage(e)}` }
			}
			if ('error' in resolved) {
				toolCallbacks.setToolStatus(toolId, { content: resolved.error, error: resolved.error })
				return bounded({ success: false, error: resolved.error })
			}
			if (isReadOnly(resolved.tool) !== isRead) {
				const error = isRead
					? `"${parsed.tool}" is not marked read-only — use call_mcp_write_tool.`
					: `"${parsed.tool}" is read-only — use call_mcp_read_tool (no confirmation needed).`
				toolCallbacks.setToolStatus(toolId, { content: error, error })
				return bounded({ success: false, error })
			}
			toolCallbacks.setToolStatus(toolId, { content: `Calling ${parsed.tool}...` })
			const model = sessionModel(helpers)
			const { result, images } = await executeTool(
				workspace,
				resolved.server,
				resolved.tool,
				parsed.arguments ?? {},
				isRead,
				!model || modelSupportsVision(model.provider, model.model)
			)
			const caption = `Image(s) returned by ${parsed.tool} on ${resolved.server.path}:`
			for (const image of images) toolCallbacks.attachToolImage?.(toolId, { image, caption })
			const ok = JSON.parse(result).success === true
			toolCallbacks.setToolStatus(toolId, {
				content: ok ? `Called ${parsed.tool}` : `Call to ${parsed.tool} failed`,
				result,
				// The card has room for one image; the model gets all of them.
				...(images.length > 0 ? { imageUrl: images[0].dataUrl } : {}),
				...(ok ? {} : { error: `Call to ${parsed.tool} failed` })
			})
			return result
		}
	}
}

/**
 * Built per session from the servers the user connected: with none, the tools
 * are not registered at all, so a workspace without an MCP connection pays no
 * per-iteration schema cost for them.
 */
export function createMcpTools(servers: McpServer[]): SessionTool<{}>[] {
	if (servers.length === 0) return []
	const serverList = servers.map((s) => s.path).join(', ')

	return [
		{
			requires: NONE,
			def: createToolDef(
				searchMcpToolsSchema,
				'search_mcp_tools',
				'Search the tools exposed by the MCP servers connected to this workspace (listed in the system prompt). Returns server + tool names to pass to call_mcp_read_tool or call_mcp_write_tool, each with the input schema its arguments must follow.'
			),
			planModeSafe: true,
			lookup: true,
			fn: async ({ args, workspace, toolId, toolCallbacks }) => {
				const parsed = searchMcpToolsSchema.parse(args)
				toolCallbacks.setToolStatus(toolId, { content: 'Searching MCP tools...' })
				const queryTokens = tokenize(parsed.query)
				// One unreachable server must not blank out the others: connecting is a
				// live network call to a third party, so a single failure is expected.
				const unavailable: string[] = []
				const perServer = await Promise.all(
					servers.map(async (server) => {
						try {
							const tools = await loadServerTools(workspace, server.path, server.editedAt)
							return tools.map((tool) => ({ server, tool }))
						} catch (e) {
							unavailable.push(
								`${server.path}: ${errorMessage(e).slice(0, MAX_SERVER_ERROR_CHARS)}`
							)
							return []
						}
					})
				)
				const scored = perServer
					.flat()
					.map((entry) => ({ ...entry, score: scoreTool(entry.tool, queryTokens) }))
					.filter((s) => s.score > 0)
					.sort((a, b) => b.score - a.score || a.tool.name.localeCompare(b.tool.name))

				if (scored.length === 0) {
					const result = boundedSearch({
						matches: [],
						hint: `No tool matched on ${serverList}. Retry with different keywords.`,
						...(unavailable.length > 0 ? { unavailable } : {})
					})
					toolCallbacks.setToolStatus(toolId, { content: 'No matching MCP tool', result })
					return result
				}
				const top = scored.slice(0, MAX_SEARCH_RESULTS)
				const result = boundedSearch({
					matches: top.map((s) => summarizeTool(s.server, s.tool)),
					...(scored.length > top.length
						? {
								note: `${scored.length - top.length} more match(es) — refine the query to see them.`
							}
						: {}),
					...(unavailable.length > 0 ? { unavailable } : {})
				})
				toolCallbacks.setToolStatus(toolId, {
					content: `Found ${top.length} MCP tool(s) for "${parsed.query}"`,
					result
				})
				return result
			}
		},
		createCallTool(servers, 'read'),
		createCallTool(servers, 'write')
	]
}
