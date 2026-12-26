import type { DisplayMessage } from '$lib/components/copilot/chat/shared'
import type { ImageMediaType } from '$lib/components/copilot/chat/imageUtils'
import type { UserDraftItemKind } from '$lib/gen'
import type {
	ArtifactKind,
	PersistedArtifact
} from '$lib/components/copilot/chat/artifacts/artifactsDB'

/** The server's `MAX_SNAPSHOT_BYTES`. */
export const MAX_SNAPSHOT_BYTES = 10 * 1024 * 1024

export type SharedSessionArtifact = {
	id: string
	name: string
	kind: ArtifactKind
	content: string
	role?: 'plan'
	/** Absent on a share made before they were kept. */
	updatedAt?: number
	version?: number
	approvedVersion?: number
}

/** An item the session edited, as its bar listed it when shared. */
export type SharedSessionEdit = {
	/** A deploy kind (`script`, `flow`, `http_trigger`, …). */
	kind: string
	/** The path it is shown and deployed at. */
	path: string
	draft: boolean
	/** Where the author's draft is stored, which a never-deployed item keeps apart from `path`.
	 *  Absent on a share made before they were kept. */
	draftKind?: UserDraftItemKind
	draftPath?: string
	draftOnly?: boolean
}

const LINKABLE_KINDS = new Set([
	'script',
	'flow',
	'app',
	'raw_app',
	'resource',
	'variable',
	'schedule'
])
// The characters the backend's path and workspace id checks accept (any letter or digit, `_`
// and `-`), plus `.` inside an item segment, never a `.` or `..` segment.
const ITEM_PATH = /^[ufg](\/(?!\.\.?(\/|$))[\p{Alphabetic}\p{Nd}_.-]+){2,}$/u
const WORKSPACE_ID = /^[\p{Alphabetic}\p{Nd}_-]+$/u

/** The snapshot's author wrote these fields: only a plain item path in a plain workspace makes
 * a link, so neither can point the reader at another page or query. */
export function isLinkableEdit(edit: Pick<SharedSessionEdit, 'kind' | 'path'>, workspace: string) {
	return LINKABLE_KINDS.has(edit.kind) && ITEM_PATH.test(edit.path) && WORKSPACE_ID.test(workspace)
}

export type SessionSnapshot = {
	messages: DisplayMessage[]
	artifacts: SharedSessionArtifact[]
	edits: SharedSessionEdit[]
	/** The workspace the edits live in: a fork, for a fork session's share, which is stored in
	 *  its parent. */
	editsWorkspace?: string
}

export function sharedSessionUrl(workspaceId: string, shareId: string): string {
	return `${window.location.origin}/shared_sessions/${encodeURIComponent(
		workspaceId
	)}/${encodeURIComponent(shareId)}`
}

/** The share's page inside the app, for a reader who belongs to its workspace. */
export function sharedSessionAppHref(workspaceId: string, shareId: string): string {
	return `/sessions/shared/${encodeURIComponent(shareId)}?workspace=${encodeURIComponent(workspaceId)}`
}

/** A row as it reads once the turn is over: the viewer can neither wait on nor answer it. */
function settled(message: DisplayMessage, keepImages: boolean): DisplayMessage {
	switch (message.role) {
		case 'tool':
			return {
				...message,
				isLoading: false,
				isQueued: false,
				isStreamingArguments: false,
				needsConfirmation: false,
				resultStream: undefined
			}
		case 'assistant':
			return { ...message, streaming: false }
		case 'user':
			return keepImages ? message : { ...message, images: undefined }
		default:
			return message
	}
}

/**
 * The snapshot a share carries. Images go first when the whole would not fit: the
 * transcript is what the link is for.
 */
export function buildSessionSnapshot(
	messages: DisplayMessage[],
	artifacts: PersistedArtifact[],
	edits: { workspace: string; items: SharedSessionEdit[] } | undefined
): SessionSnapshot {
	const sharedArtifacts: SharedSessionArtifact[] = artifacts.map((a) => ({
		id: a.id,
		name: a.name,
		kind: a.kind,
		content: a.content,
		role: a.role,
		updatedAt: a.updatedAt,
		version: a.version,
		approvedVersion: a.approvedVersion
	}))
	for (const keepImages of [true, false]) {
		const snapshot: SessionSnapshot = {
			messages: messages.map((m) => settled(m, keepImages)),
			artifacts: sharedArtifacts,
			edits: edits?.items ?? [],
			editsWorkspace: edits?.workspace
		}
		if (new TextEncoder().encode(JSON.stringify(snapshot)).length <= MAX_SNAPSHOT_BYTES) {
			return snapshot
		}
	}
	throw new Error(
		`the session is larger than the ${MAX_SNAPSHOT_BYTES / 1024 / 1024} MB a share can hold`
	)
}

function isInlineImage(url: unknown): url is string {
	return typeof url === 'string' && url.startsWith('data:image/')
}

function isRecord(value: unknown): value is Record<string, unknown> {
	return typeof value === 'object' && value !== null && !Array.isArray(value)
}

function str(value: unknown): string | undefined {
	return typeof value === 'string' ? value : undefined
}

function records(value: unknown): Record<string, unknown>[] {
	return Array.isArray(value) ? value.filter(isRecord) : []
}

/**
 * A row rebuilt from the fields that only display. Everything else the live chat carries on a
 * row is an affordance acting as whoever has the page open (a run form, a question to answer,
 * a run to inspect, an item to open) or a pending state that mounts one, so it never survives:
 * the author controls every byte of the snapshot.
 */
function readMessage(m: Record<string, unknown>, index: number): DisplayMessage | undefined {
	const content = str(m.content) ?? ''
	switch (m.role) {
		case 'user':
			return {
				role: 'user',
				content,
				index,
				synthetic: m.synthetic === true ? true : undefined,
				images: records(m.images)
					.filter((i) => isInlineImage(i.dataUrl))
					.map((i) => ({
						dataUrl: i.dataUrl as string,
						mediaType: i.mediaType as ImageMediaType,
						name: str(i.name)
					})),
				pastes: records(m.pastes)
					.filter((p) => typeof p.id === 'number' && typeof p.content === 'string')
					.map((p) => ({
						id: p.id as number,
						lines: typeof p.lines === 'number' ? p.lines : 0,
						content: p.content as string
					})),
				files: records(m.files)
					.filter((f) => typeof f.name === 'string' && typeof f.content === 'string')
					.map((f) => ({ name: f.name as string, content: f.content as string }))
			}
		case 'assistant':
			return {
				role: 'assistant',
				content,
				reasoning: str(m.reasoning),
				reasoningDurationMs:
					typeof m.reasoningDurationMs === 'number' ? m.reasoningDurationMs : undefined,
				createdAt: str(m.createdAt)
			}
		case 'tool':
			return {
				role: 'tool',
				tool_call_id: str(m.tool_call_id) ?? `shared-${index}`,
				content,
				toolName: str(m.toolName),
				readsAgent: m.readsAgent === true,
				parameters: m.parameters,
				result: m.result,
				logs: str(m.logs),
				error: str(m.error),
				showDetails: m.showDetails === true,
				imageUrl: isInlineImage(m.imageUrl) ? m.imageUrl : undefined,
				planArtifactId: str(m.planArtifactId),
				planVersion: typeof m.planVersion === 'number' ? m.planVersion : undefined,
				blockedByPlanMode: m.blockedByPlanMode === true,
				declinedByUser: m.declinedByUser === true
			}
		case 'summary':
			return { role: 'summary', content }
		case 'event':
			return m.kind === 'stopped' || m.kind === 'dropped'
				? { role: 'event', kind: m.kind, content }
				: undefined
		default:
			return undefined
	}
}

/**
 * A snapshot as the viewer may render it: rows rebuilt by {@link readMessage}, and an attached
 * image only from an inline data URL, since any other source would load a third-party resource
 * on behalf of whoever opens the link. Images inside rendered text are left to the transcript's
 * markdown renderers (`setUntrustedImages`).
 */
export function readSessionSnapshot(raw: unknown): SessionSnapshot {
	const snapshot = isRecord(raw) ? raw : {}
	const messages = records(snapshot.messages)
		.map(readMessage)
		.filter((m): m is DisplayMessage => m !== undefined)
	const artifacts = records(snapshot.artifacts)
		.filter(
			(a) =>
				typeof a.id === 'string' &&
				typeof a.name === 'string' &&
				typeof a.content === 'string' &&
				(a.kind === 'md' || a.kind === 'html')
		)
		.map((a) => ({
			id: a.id as string,
			name: a.name as string,
			kind: a.kind as ArtifactKind,
			content: a.content as string,
			role: a.role === 'plan' ? ('plan' as const) : undefined,
			updatedAt: num(a.updatedAt),
			version: num(a.version),
			approvedVersion: num(a.approvedVersion)
		}))
	const edits = records(snapshot.edits)
		.filter((e) => typeof e.kind === 'string' && typeof e.path === 'string')
		.map((e) => ({
			kind: e.kind as string,
			path: e.path as string,
			draft: e.draft === true,
			draftKind: str(e.draftKind) as UserDraftItemKind | undefined,
			draftPath: str(e.draftPath),
			draftOnly: e.draftOnly === true
		}))
	return { messages, artifacts, edits, editsWorkspace: str(snapshot.editsWorkspace) }
}

function num(value: unknown): number | undefined {
	return typeof value === 'number' && Number.isFinite(value) ? value : undefined
}
