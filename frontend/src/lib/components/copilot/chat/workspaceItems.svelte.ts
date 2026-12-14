import {
	AppService,
	AzureTriggerService,
	EmailTriggerService,
	FlowService,
	GcpTriggerService,
	HttpTriggerService,
	KafkaTriggerService,
	MqttTriggerService,
	AmqpTriggerService,
	NatsTriggerService,
	PostgresTriggerService,
	ResourceService,
	ScheduleService,
	ScriptService,
	SqsTriggerService,
	VariableService,
	WebsocketTriggerService
} from '$lib/gen'
import { itemHref as offboardingItemHref } from '$lib/components/offboarding-utils'
import { asAppIcon, type AppIcon } from '$lib/components/apps/appIcon'
import { findAndReplace } from 'mdast-util-find-and-replace'
import { visit } from 'unist-util-visit'
import type { Root, InlineCode, Link } from 'mdast'
import type { CreatedResourceAction, ToolDisplayAction } from './shared'
// Leaf module, deliberately not './shared' — see the header of itemPreview.ts.
import { openItemPreviewAction } from './itemPreview'

export type WindmillItemKind =
	| 'script'
	| 'flow'
	| 'app'
	| 'variable'
	| 'resource'
	/** An `ai_agent` resource, which has its own pages. */
	| 'agent'
	| 'schedule'
	| 'http_trigger'
	| 'websocket_trigger'
	| 'kafka_trigger'
	| 'nats_trigger'
	| 'postgres_trigger'
	| 'mqtt_trigger'
	| 'amqp_trigger'
	| 'sqs_trigger'
	| 'gcp_trigger'
	| 'azure_trigger'
	| 'email_trigger'

export interface WorkspaceItemEntry {
	kind: WindmillItemKind
	path: string
	targetKind?: WorkspaceItemTargetKind
	/** Apps only. Both kinds share the `app` kind and the same `/apps/get/<path>` route,
	 * so this flag is all that tells them apart downstream. */
	rawApp?: boolean
	/** A deployed app's icon, as the app list returns it. */
	icon?: AppIcon
	/** Scripts, flows and apps that exist only as the viewer's draft: no deployed version,
	 * so only their editor can open them. */
	draftOnly?: boolean
}

export type WorkspaceItemTargetKind = 'script' | 'flow'

/**
 * Matches Windmill paths of the form `u/<owner>/<path>` or `f/<folder>/<path>`.
 *
 * Owners may contain `[A-Za-z0-9._-]`; the trailing path can include dots and slashes
 * (sub-paths, version segments) but must end on an alphanumeric / underscore / hyphen —
 * this prevents the regex from gobbling sentence punctuation like the period in
 * "look at f/foo/bar."
 *
 * The negative lookbehind prevents matches embedded in URLs or longer identifiers.
 */
export const WINDMILL_PATH_REGEX =
	/(?<![A-Za-z0-9/_.\-])([uf]\/[A-Za-z0-9_.\-]+\/[A-Za-z0-9_./\-]*[A-Za-z0-9_\-])/g

/**
 * Anchored variant of {@link WINDMILL_PATH_REGEX} for use against a whole string —
 * matches when the entire input is exactly a path (after trimming).
 */
const WINDMILL_PATH_EXACT_REGEX = /^[uf]\/[A-Za-z0-9_.\-]+\/[A-Za-z0-9_./\-]*[A-Za-z0-9_\-]$/

function workspaceItemTriggerKind(kind: WindmillItemKind): CreatedResourceAction['triggerKind'] {
	if (!kind.endsWith('_trigger')) return undefined
	return kind.slice(0, -'_trigger'.length) as CreatedResourceAction['triggerKind']
}

/**
 * Build the in-app URL for a resolved workspace item.
 *
 * The workspace query param goes before the hash so the SvelteKit router still applies
 * it; the hash fragment is preserved for destination pages that consume it.
 */
export function itemHref(entry: WorkspaceItemEntry, workspace?: string): string {
	const raw =
		(entry.draftOnly && draftEditHref(entry)) ||
		(entry.kind === 'agent' ? agentEditHref(entry.path) : undefined) ||
		offboardingItemHref(entry.kind, entry.path) ||
		'#'
	if (!workspace) return raw
	workspace = encodeURIComponent(workspace)
	const hashIdx = raw.indexOf('#')
	if (hashIdx === -1) {
		return raw.includes('?') ? `${raw}&workspace=${workspace}` : `${raw}?workspace=${workspace}`
	}
	const pathPart = raw.slice(0, hashIdx)
	const hashPart = raw.slice(hashIdx)
	const sep = pathPart.includes('?') ? '&' : '?'
	return `${pathPart}${sep}workspace=${workspace}${hashPart}`
}

/** The agent editor, which shows the user's draft of the agent when there is one. */
export function agentEditHref(path: string): string {
	return `/agents/edit/${path}`
}

function draftEditHref(entry: WorkspaceItemEntry): string | undefined {
	switch (entry.kind) {
		case 'script':
			return `/scripts/edit/${entry.path}`
		case 'flow':
			return `/flows/edit/${entry.path}`
		case 'app':
			return `/apps${entry.rawApp ? '_raw' : ''}/edit/${entry.path}`
		default:
			return undefined
	}
}

type WorkspaceItemListResult = Array<{
	path: string
	icon?: unknown
	is_flow?: boolean | null
	raw_app?: boolean | null
	draft_only?: boolean | null
	draft_path?: string | null
	resource_type?: string
}>

const workspaceItemLoaders: Array<{
	kind: WindmillItemKind
	list: (workspace: string) => Promise<WorkspaceItemListResult>
}> = [
	// First writer wins on path collisions. Keep resources before variables because
	// Windmill creates a companion variable for each resource at the same path.
	{
		kind: 'script',
		list: (workspace) => ScriptService.listScripts({ workspace, includeDraftOnly: true })
	},
	{
		kind: 'flow',
		list: (workspace) => FlowService.listFlows({ workspace, includeDraftOnly: true })
	},
	{ kind: 'app', list: (workspace) => AppService.listApps({ workspace, includeDraftOnly: true }) },
	{ kind: 'resource', list: (workspace) => ResourceService.listResource({ workspace }) },
	{ kind: 'variable', list: (workspace) => VariableService.listVariable({ workspace }) },
	{ kind: 'schedule', list: (workspace) => ScheduleService.listSchedules({ workspace }) },
	{ kind: 'http_trigger', list: (workspace) => HttpTriggerService.listHttpTriggers({ workspace }) },
	{
		kind: 'websocket_trigger',
		list: (workspace) => WebsocketTriggerService.listWebsocketTriggers({ workspace })
	},
	{
		kind: 'kafka_trigger',
		list: (workspace) => KafkaTriggerService.listKafkaTriggers({ workspace })
	},
	{ kind: 'nats_trigger', list: (workspace) => NatsTriggerService.listNatsTriggers({ workspace }) },
	{
		kind: 'postgres_trigger',
		list: (workspace) => PostgresTriggerService.listPostgresTriggers({ workspace })
	},
	{ kind: 'mqtt_trigger', list: (workspace) => MqttTriggerService.listMqttTriggers({ workspace }) },
	{ kind: 'amqp_trigger', list: (workspace) => AmqpTriggerService.listAmqpTriggers({ workspace }) },
	{ kind: 'sqs_trigger', list: (workspace) => SqsTriggerService.listSqsTriggers({ workspace }) },
	{ kind: 'gcp_trigger', list: (workspace) => GcpTriggerService.listGcpTriggers({ workspace }) },
	{
		kind: 'azure_trigger',
		list: (workspace) => AzureTriggerService.listAzureTriggers({ workspace })
	},
	{
		kind: 'email_trigger',
		list: (workspace) => EmailTriggerService.listEmailTriggers({ workspace })
	}
]

/**
 * Reactive registry that caches workspace item paths per workspace.
 *
 * - Loads lazily on first call to `ensureLoaded`
 * - Dedups concurrent in-flight loads
 * - Exposes a reactive map (`$state`) so consumers re-render once data lands
 */
class WorkspaceItemRegistry {
	#byWorkspace: Map<string, Map<string, WorkspaceItemEntry>> = $state(new Map())
	#inflight: Map<string, Promise<void>> = new Map()

	private async load(workspace: string): Promise<void> {
		const loadedItems = await Promise.all(
			workspaceItemLoaders.map(async ({ kind, list }) => ({
				kind,
				items: await list(workspace).catch(() => [])
			}))
		)

		const map = new Map<string, WorkspaceItemEntry>()
		for (const { kind, items } of loadedItems) {
			for (const it of items) {
				if (!map.has(it.path)) {
					map.set(it.path, {
						kind: kind === 'resource' && it.resource_type === 'ai_agent' ? 'agent' : kind,
						path: it.path,
						targetKind:
							typeof it.is_flow === 'boolean' ? (it.is_flow ? 'flow' : 'script') : undefined,
						rawApp: kind === 'app' ? it.raw_app === true : undefined,
						icon: kind === 'app' ? asAppIcon(it.icon) : undefined,
						draftOnly: it.draft_only === true || undefined
					})
				}
			}
		}
		// A draft is often stored at an autogenerated `u/<user>/draft_<uuid>` path while its
		// author — and the chat — call it by `draft_path`. Resolve that name to the stored item,
		// after every real path so an item actually living there keeps it.
		for (const { kind, items } of loadedItems) {
			for (const it of items) {
				const entry = map.get(it.path)
				if (it.draft_path && entry?.kind === kind && !map.has(it.draft_path)) {
					map.set(it.draft_path, entry)
				}
			}
		}

		// Build a new outer map to trigger reactivity on consumers using $derived.
		const next = new Map(this.#byWorkspace)
		next.set(workspace, map)
		this.#byWorkspace = next
	}

	/** Ensure the workspace items are loaded. Returns the in-flight promise if any. */
	ensureLoaded(workspace: string): Promise<void> {
		if (!workspace) return Promise.resolve()
		if (this.#byWorkspace.has(workspace)) return Promise.resolve()
		let pending = this.#inflight.get(workspace)
		if (!pending) {
			pending = this.load(workspace).finally(() => this.#inflight.delete(workspace))
			this.#inflight.set(workspace, pending)
		}
		return pending
	}

	/** Synchronously resolve a path. Returns undefined if the workspace isn't loaded yet. */
	resolve(workspace: string, path: string): WorkspaceItemEntry | undefined {
		if (!workspace) return undefined
		return this.#byWorkspace.get(workspace)?.get(path)
	}

	/** Whether the registry has data for the given workspace. */
	isLoaded(workspace: string): boolean {
		return this.#byWorkspace.has(workspace)
	}
}

export const workspaceItemRegistry = new WorkspaceItemRegistry()

/** Extract every Windmill-looking path from raw text (no resolution against the registry). */
export function extractCandidatePaths(text: string | undefined | null): string[] {
	if (!text) return []
	const seen = new Set<string>()
	for (const match of text.matchAll(WINDMILL_PATH_REGEX)) {
		seen.add(match[1])
	}
	return [...seen]
}

/**
 * The in-app action a resolved path link runs instead of opening a new tab, or undefined
 * when the kind has none (its link then stays outbound). Returning an action does not mean
 * it can run on this surface — only the sessions page hosts a preview panel, so callers
 * gate on `hasToolDisplayActionHandler(action.type)`.
 */
export function workspaceItemAction(
	kind: WindmillItemKind | undefined,
	path: string | undefined,
	targetKind?: WorkspaceItemTargetKind,
	rawApp?: boolean
): ToolDisplayAction | undefined {
	if (!kind || !path) return undefined

	// 'view' throughout: this registry is loaded without `include_draft_only`, so a
	// path only resolves here once something is deployed at it. A mention in prose
	// names the item as it stands, which is that deployed version — the model shows
	// its own fresh drafts through `open_preview` and the write-result card instead.
	if (kind === 'script' || kind === 'flow') {
		return openItemPreviewAction(kind, path, 'view')
	}

	// Raw apps only. A legacy drag-and-drop app has no editor the panel can host, and
	// legacy items are not extended onto new surfaces — its link stays outbound.
	if (kind === 'app') {
		return rawApp ? openItemPreviewAction('raw_app', path, 'view') : undefined
	}

	const base = {
		id: `open_workspace_item:${kind}:${path}`,
		type: 'open_created_resource' as const,
		label: `Open ${path}`,
		path
	}

	if (kind === 'resource' || kind === 'agent' || kind === 'variable') {
		return { ...base, resource: kind }
	}

	if (kind === 'schedule') {
		return targetKind ? { ...base, resource: 'schedule', targetKind } : undefined
	}

	const triggerKind = workspaceItemTriggerKind(kind)
	if (!triggerKind || !targetKind) return undefined
	return { ...base, resource: 'trigger', triggerKind, targetKind }
}

/** Build the link node used to replace a resolved path token. */
function buildPathLinkNode(
	entry: WorkspaceItemEntry,
	displayPath: string,
	workspace: string | undefined
): Link {
	const hProperties: Record<string, string> = {
		'data-wm-kind': entry.kind,
		'data-wm-path': entry.path
	}
	if (entry.targetKind) {
		hProperties['data-wm-target-kind'] = entry.targetKind
	}
	if (entry.rawApp) {
		hProperties['data-wm-raw-app'] = 'true'
	}
	if (workspace) {
		hProperties['data-wm-workspace'] = workspace
	}

	return {
		type: 'link',
		url: itemHref(entry, workspace),
		title: null,
		data: {
			hProperties
		},
		children: [{ type: 'text', value: displayPath }]
	}
}

/**
 * Remark plugin that rewrites Windmill path tokens (`u/...`, `f/...`) into link nodes,
 * but only when the path resolves to a known workspace item.
 *
 * Handles two cases:
 * 1. Bare path tokens in regular text — handled by `findAndReplace`, which only visits Text
 *    nodes (so fenced code and inline code are naturally skipped). We additionally `ignore`
 *    existing `link` nodes so we don't break autolinked URLs.
 * 2. Inline-code spans whose entire content is a single path — handled by a second pass via
 *    `unist-util-visit`. LLMs often wrap identifiers in backticks (`` `u/admin/foo` ``);
 *    when the inline code is *just* a path we treat the backticks as styling and replace
 *    the node with a link pill. Mixed inline-code content (e.g. `` `f/foo + extra text` ``)
 *    is left untouched.
 */
export function remarkWindmillPaths(options: {
	resolve: (path: string) => WorkspaceItemEntry | undefined
	workspace?: string
}) {
	return () => (tree: Root) => {
		findAndReplace(
			tree,
			[
				WINDMILL_PATH_REGEX,
				(_match: string, path: string) => {
					const entry = options.resolve(path)
					if (!entry) return false
					return buildPathLinkNode(entry, path, options.workspace)
				}
			],
			{ ignore: ['link', 'linkReference'] }
		)

		visit(tree, 'inlineCode', (node: InlineCode, index, parent) => {
			if (!parent || typeof index !== 'number') return
			const value = node.value.trim()
			if (!WINDMILL_PATH_EXACT_REGEX.test(value)) return
			const entry = options.resolve(value)
			if (!entry) return
			parent.children[index] = buildPathLinkNode(entry, value, options.workspace) as any
		})
	}
}
