/**
 * Draft deploy/discard orchestration for the compare page's "draft" mode.
 *
 * Drafts only exist for scripts, flows and apps (the `draft_type` enum). A draft
 * is the editor's serialized state stored in the `draft` table; deploying it is
 * the same create/update call the editor makes on "Deploy", which auto-deletes
 * the matching draft server-side (unless `skip_draft_deletion`) — so we never
 * call `deleteDraft` after a successful deploy. The lock/dependency job runs
 * async, exactly as in the editor.
 *
 * Discarding branches on `draft_only`: a `draft_only` item exists only as a
 * draft, so discarding deletes the whole item (mirrors `common/table/*Row.svelte`);
 * a draft on an already-deployed item just deletes the draft row.
 */
import { writable } from 'svelte/store'
import {
	DraftService,
	ScriptService,
	FlowService,
	AppService,
	VariableService,
	ResourceService,
	ScheduleService,
	HttpTriggerService,
	WebsocketTriggerService,
	PostgresTriggerService,
	KafkaTriggerService,
	NatsTriggerService,
	MqttTriggerService,
	AmqpTriggerService,
	SqsTriggerService,
	GcpTriggerService,
	AzureTriggerService,
	EmailTriggerService,
	type Flow,
	type Policy,
	type UserDraftOverlay,
	type UserDraftItemKind
} from '$lib/gen'
import type { App } from '$lib/components/apps/types'
import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
import { apiErrorMessage } from '$lib/utils'
import type { DeployResult } from '$lib/utils_workspace_deploy'
import { TRIGGER_RUNTIME_IGNORE } from '$lib/utils_deployable'
import { deployRawAppDraft } from '$lib/rawAppDeploy'
import { canonicalRawAppDiffValue } from '$lib/components/raw_apps/utils'
import { classicAppDraftParts } from '$lib/appDiffSides'
import { asAppIcon, draftIcon, iconField } from '$lib/components/apps/appIcon'
import {
	appDraftSettings,
	draftOrDeployedSettings,
	policySettings,
	withDraftPolicySettings,
	withoutSharedPolicySettings
} from '$lib/components/apps/editor/appDraftSettings'
import { invalidateWorkspaceDrafts } from '$lib/workspaceDrafts.svelte'
import { invalidateWorkspaceComparison } from '$lib/workspaceComparison'
import { setLocalDraftHint } from '$lib/localDraftHints.svelte'
import { isAdminIn } from '$lib/user'
import { deployTriggers, runnableTriggerDrafts, type Trigger } from '$lib/components/triggers/utils'
import { saveScheduleFromCfg } from '$lib/components/flows/scheduleUtils'
import { dropStaleStepLocks } from '$lib/components/flows/staleStepLocks'
import { saveHttpRouteFromCfg } from '$lib/components/triggers/http/utils'
import { saveWebsocketTriggerFromCfg } from '$lib/components/triggers/websocket/utils'
import { savePostgresTriggerFromCfg } from '$lib/components/triggers/postgres/utils'
import { saveKafkaTriggerFromCfg } from '$lib/components/triggers/kafka/utils'
import { saveNatsTriggerFromCfg } from '$lib/components/triggers/nats/utils'
import { saveMqttTriggerFromCfg } from '$lib/components/triggers/mqtt/utils'
import { saveAmqpTriggerFromCfg } from '$lib/components/triggers/amqp/utils'
import { saveSqsTriggerFromCfg } from '$lib/components/triggers/sqs/utils'
import { saveGcpTriggerFromCfg } from '$lib/components/triggers/gcp/utils'
import { saveAzureTriggerFromCfg } from '$lib/components/triggers/azure/utils'
import { saveEmailTriggerFromCfg } from '$lib/components/triggers/email/utils'
import { markAgentWritten } from '$lib/components/flows/agentEditorStore.svelte'

export type DraftKind = UserDraftItemKind

export type FlowTriggerReviewRequest = {
	kind: 'flow' | 'script'
	workspace: string
	destination: string
	triggers: Trigger[]
	runnable: Pick<Flow, 'schema' | 'on_behalf_of' | 'on_behalf_of_email'>
}

/** An empty selection deploys the runnable alone. Canceling leaves its draft intact. */
export type ReviewFlowTriggers = (
	request: FlowTriggerReviewRequest
) => Promise<Trigger[] | undefined>

export type DraftDeployResult = DeployResult & {
	noop?: boolean
	canceled?: boolean
	partial?: 'retained' | 'original'
	cleanupWarning?: string
}

/** Kind → "get by path with draft overlay" call, for kinds whose draft is the
 * editor's flat config (all but script/flow/app, handled below). Feature-gated
 * trigger services 404 when the backend lacks the kind; the caller surfaces it. */
const OVERLAY_GETTERS: Partial<
	Record<DraftKind, (workspace: string, path: string) => Promise<any>>
> = {
	variable: (workspace, path) =>
		VariableService.getVariable({ workspace, path, decryptSecret: false, getDraft: true }),
	resource: (workspace, path) => ResourceService.getResource({ workspace, path, getDraft: true }),
	trigger_schedule: (workspace, path) =>
		ScheduleService.getSchedule({ workspace, path, getDraft: true }),
	trigger_http: (workspace, path) =>
		HttpTriggerService.getHttpTrigger({ workspace, path, getDraft: true }),
	trigger_websocket: (workspace, path) =>
		WebsocketTriggerService.getWebsocketTrigger({ workspace, path, getDraft: true }),
	trigger_postgres: (workspace, path) =>
		PostgresTriggerService.getPostgresTrigger({ workspace, path, getDraft: true }),
	trigger_kafka: (workspace, path) =>
		KafkaTriggerService.getKafkaTrigger({ workspace, path, getDraft: true }),
	trigger_nats: (workspace, path) =>
		NatsTriggerService.getNatsTrigger({ workspace, path, getDraft: true }),
	trigger_mqtt: (workspace, path) =>
		MqttTriggerService.getMqttTrigger({ workspace, path, getDraft: true }),
	trigger_amqp: (workspace, path) =>
		AmqpTriggerService.getAmqpTrigger({ workspace, path, getDraft: true }),
	trigger_sqs: (workspace, path) =>
		SqsTriggerService.getSqsTrigger({ workspace, path, getDraft: true }),
	trigger_gcp: (workspace, path) =>
		GcpTriggerService.getGcpTrigger({ workspace, path, getDraft: true }),
	trigger_azure: (workspace, path) =>
		AzureTriggerService.getAzureTrigger({ workspace, path, getDraft: true }),
	trigger_email: (workspace, path) =>
		EmailTriggerService.getEmailTrigger({ workspace, path, getDraft: true })
}

/** Whether `getDraftDiffValues` can produce a diff for this kind at all. The
 * script/flow/app family is handled inline; every other kind needs an overlay
 * getter and throws without one — several trigger kinds have none. */
export function canDiffDraftKind(kind: DraftKind): boolean {
	return (
		kind === 'script' ||
		kind === 'flow' ||
		kind === 'app' ||
		kind === 'raw_app' ||
		OVERLAY_GETTERS[kind] !== undefined
	)
}

/** Strip the per-user draft-overlay metadata, returning `{deployed, draft}`. */
function splitOverlay(r: any): {
	deployed: any
	draft: any
	hasDraft: boolean
	noDeployed: boolean
} {
	const {
		draft,
		is_draft: _i,
		draft_saved_at: _c,
		no_deployed,
		other_drafts_users: _o,
		...deployed
	} = r
	return {
		deployed,
		draft: draft ?? deployed,
		hasDraft: draft != null,
		noDeployed: no_deployed === true
	}
}

export interface DraftDiffValues {
	deployed: unknown
	draft: unknown
	/** False when the overlay carried no draft row (the item's own value was used as the draft side). */
	hasDraft: boolean
	/** True when the item has never been deployed (`draft_only` overlay). */
	noDeployed: boolean
}

// Empty-but-valid "deployed" shapes for draft_only items. A bare `{}` breaks
// the flow graph diff (needs `value.modules`) and hangs the drawer, so each
// listed kind gets a minimal shape; unlisted kinds fall back to `{}`.
const EMPTY_DEPLOYED: Partial<Record<DraftKind, (draft: any) => unknown>> = {
	script: (draft) => ({ content: '', language: draft?.language, schema: {} }),
	flow: () => ({ summary: '', value: { modules: [] }, schema: {} }),
	app: () => ({ summary: '', value: {} })
}

// Server-managed script-row fields, stripped from BOTH sides of a draft diff:
// never user-edited, they are either identical noise (created_at, workspace_id)
// or spuriously different (lock is recomputed at deploy). The draft-side
// pinned-base `parent_hash` is stripped separately, like the flow `version_id`.
const SCRIPT_ROW_RUNTIME_IGNORE = new Set([
	'workspace_id',
	'hash',
	'parent_hash',
	'parent_hashes',
	'created_at',
	'created_by',
	'archived',
	'deleted',
	'extra_perms',
	'lock',
	'lock_error_logs',
	'starred',
	'has_draft',
	'draft_only',
	'assets',
	'marked'
])

function stripScriptRowRuntime(row: any): Record<string, unknown> {
	if (!row || typeof row !== 'object') return {}
	return Object.fromEntries(Object.entries(row).filter(([k]) => !SCRIPT_ROW_RUNTIME_IGNORE.has(k)))
}

/** Canonicalize a raw draft value onto the same shape `getDraftDiffValues`
 * yields for its draft side, so a value read from an in-memory editor cell
 * diffs cleanly against a deployed side (and compares equal to its own
 * persisted form instead of differing on stripped fields). */
export function canonicalDraftSideValue(kind: DraftKind, value: unknown): unknown {
	if (kind === 'script') return stripScriptRowRuntime(value)
	if (kind === 'raw_app') return canonicalRawAppDiffValue((value ?? {}) as Record<string, any>)
	if (kind === 'app') {
		const parts = classicAppDraftParts(value)
		return {
			summary: parts.summary ?? '',
			value: parts.value,
			...(parts.policy ? { policy: policySettings(parts.policy) } : {}),
			...(parts.labels ? { labels: parts.labels } : {}),
			...(parts.icon !== undefined ? { icon: asAppIcon(parts.icon) ?? null } : {})
		}
	}
	if (kind === 'flow' && value !== null && typeof value === 'object') {
		const { version_id: _v, ...rest } = value as Record<string, unknown>
		return rest
	}
	// Drawer kinds (variables/resources/schedules/triggers): the editor-state
	// shape diverges from the backend row — same canonicalization the overlay
	// diff applies.
	return canonicalizeDraftDiffValue(kind, value, true)
}

// Schedule & trigger rows drop the same runtime/server-managed fields as the
// fork/compare path so the diff shows only config changes — reuse that set
// (the authoritative mirror of the backend `TRIGGER_COMPARE_IGNORE`).
function stripScheduleTriggerRuntime(row: any): Record<string, unknown> {
	if (!row || typeof row !== 'object') return {}
	return Object.fromEntries(Object.entries(row).filter(([k]) => !TRIGGER_RUNTIME_IGNORE.has(k)))
}

/**
 * Project a variable/resource/schedule/trigger value — given in either its
 * deployed backend-row shape or its draft editor-state shape — onto one
 * canonical field set, so the deployed and draft sides of a diff are comparable
 * and read as labeled rows instead of structural noise (variable `variable.value`
 * vs `value`, resource `args` vs `value`, schedule/trigger runtime fields). This
 * matches the shaping the compare page applies via `getItemValue`. `isDraft`
 * selects the editor-state field names; secret variable values are masked.
 */
function canonicalizeDraftDiffValue(kind: DraftKind, raw: any, isDraft: boolean): unknown {
	if (!raw || typeof raw !== 'object') return raw ?? {}
	if (kind === 'variable') {
		// draft: { variable: { value, is_secret, description }, value_valid_until, labels, wsSpecific }
		// deployed row: { value, is_secret, description, value_valid_until, labels, ws_specific }
		const v = isDraft ? (raw.variable ?? {}) : raw
		const is_secret = !!v.is_secret
		return {
			value: is_secret ? '<secret>' : (v.value ?? ''),
			is_secret,
			description: v.description ?? '',
			value_valid_until: raw.value_valid_until ?? undefined,
			labels: raw.labels ?? undefined,
			ws_specific: (isDraft ? raw.wsSpecific : raw.ws_specific) ?? undefined
		}
	}
	if (kind === 'resource') {
		// draft: { args, description, resource_type, labels, wsSpecific }
		// deployed row: { value, description, resource_type, labels, ws_specific }
		// An agent's identity is in its deployed value and never in a draft, which is not an edit.
		let value = (isDraft ? raw.args : raw.value) ?? {}
		if (raw.resource_type === 'ai_agent') {
			const { on_behalf_of: _, ...rest } = value
			value = rest
		}
		return {
			value,
			description: raw.description ?? '',
			resource_type: raw.resource_type ?? undefined,
			labels: raw.labels ?? undefined,
			ws_specific: (isDraft ? raw.wsSpecific : raw.ws_specific) ?? undefined
		}
	}
	// schedule + triggers: same field names on both sides — drop runtime noise.
	return stripScheduleTriggerRuntime(raw)
}

/** What a draft-only app deploys with when its draft carries no policy, as a draft saved before
 *  drafts carried one does: a new app's sandboxed policy, since an empty one deploys it
 *  unsandboxed. The diff shows the same, or it would show a policy the deploy does not store. */
const DRAFT_ONLY_APP_POLICY: Policy = { execution_mode: 'publisher', sandbox: true }

/**
 * Fetch the deployed value and the draft value for an item, for the DiffDrawer
 * (`mode: 'simple'`, original = deployed, current = draft). For a `draft_only`
 * item there is no real deployed value, so the deployed side is a minimal
 * empty-but-valid shape and the draft shows as entirely new. DiffDrawer cleans
 * both sides via `cleanValueProperties`, so raw objects are fine here.
 */
export async function getDraftDiffValues(
	kind: DraftKind,
	path: string,
	workspace: string,
	draftOnly = false
): Promise<DraftDiffValues> {
	// A `draft_only` item can keep its content in the row itself with no separate
	// draft-table row (e.g. a flow created via createFlow(draft_only: true), like
	// `u/admin/new`). There `draft` is null, so the draft side must fall back to
	// the row's own value — otherwise the diff "after" is empty and nothing shows.
	// Strip overlay metadata (is_draft / draft_saved_at / draft_base / no_deployed /
	// other_drafts_users) from the deployed side so the diff doesn't show the
	// per-user markers as noise.
	if (kind === 'script') {
		const r = (await ScriptService.getScriptByPath({ workspace, path, getDraft: true })) as any
		const {
			draft,
			is_draft: _i,
			draft_saved_at: _c,
			draft_base: _b,
			no_deployed,
			other_drafts_users: _o,
			hash: _h,
			...deployed
		} = r
		const draftValue = stripScriptRowRuntime(draft ?? deployed)
		return {
			deployed: draftOnly ? EMPTY_DEPLOYED.script!(draftValue) : stripScriptRowRuntime(deployed),
			draft: draftValue,
			hasDraft: draft != null,
			noDeployed: no_deployed === true
		}
	} else if (kind === 'flow') {
		const r = (await FlowService.getFlowByPath({ workspace, path, getDraft: true })) as any
		const {
			draft,
			is_draft: _i,
			draft_saved_at: _c,
			draft_base: _b,
			no_deployed,
			other_drafts_users: _o,
			version_id: _v,
			...deployed
		} = r
		// Strip the draft's pinned base `version_id` (which differs from the deployed
		// head for a stale draft) so it never renders as a spurious diff line.
		const { version_id: _dv, ...draftValue } = (draft ?? deployed) as any
		return {
			deployed: draftOnly ? EMPTY_DEPLOYED.flow!(draftValue) : deployed,
			draft: draftValue,
			hasDraft: draft != null,
			noDeployed: no_deployed === true
		}
	} else if (kind === 'app' || kind === 'raw_app') {
		// A never-deployed raw app has no `app` row; the backend resolves the
		// draft kind from `rawApp`, so it MUST be set or the lookup 404s.
		const r = (await AppService.getAppByPath({
			workspace,
			path,
			getDraft: true,
			rawApp: kind === 'raw_app'
		})) as any
		if (kind === 'raw_app' || r.raw_app === true) {
			// Raw-app drafts are stored flat (files/runnables/data top-level) while the
			// deployed row nests them under `value`, and deployed inline scripts carry
			// server-recomputed locks. Canonicalize both onto the same shape with the
			// post-deploy noise stripped — the same module the editor's Diff button uses.
			// A staged rename (`draft_path`) changes where deploy lands the app —
			// compare it as `path` on both sides so a rename-only draft diffs.
			const rawDraftPath = (r.draft?.draft_path as string | undefined) ?? r.path
			// Who can open a deployed app is set from the Share dialog, never drafted.
			const shared = (v: Record<string, any>) =>
				draftOnly ? v : { ...v, policy: withoutSharedPolicySettings(v.policy) }
			const draftSide = canonicalRawAppDiffValue(r.draft ?? r)
			if (r.draft) draftSide.icon = draftIcon(r.draft, r.icon) ?? null
			return {
				deployed: draftOnly
					? canonicalRawAppDiffValue({})
					: shared({ ...canonicalRawAppDiffValue(r), path: r.path }),
				draft: shared({ ...draftSide, path: rawDraftPath }),
				hasDraft: r.draft != null,
				noDeployed: r.no_deployed === true
			}
		}
		// Classic app: the editor drafts the bare grid with summary/draft_path
		// mirrored into it, while the row keeps summary as a column beside
		// `value`. Both sides reduce to `{ summary, value }` with the metadata
		// extracted from the grid, so a summary edit diffs as a summary edit and
		// the grid never diffs against draft-only markers.
		// The settings are compared too, or a settings-only draft reads as equal to the deployed
		// app and the auto-prune drops it.
		const deployedParts = classicAppDraftParts(r.value)
		const draftParts = r.draft != null ? classicAppDraftParts(r.draft) : deployedParts
		const deployed = {
			summary: r.summary ?? '',
			value: deployedParts.value,
			path: r.path,
			...appDraftSettings(r)
		}
		return {
			deployed: draftOnly ? EMPTY_DEPLOYED.app!(undefined) : deployed,
			draft: {
				summary: draftParts.summary ?? r.summary ?? '',
				value: draftParts.value,
				path: draftParts.draftPath ?? r.path,
				...draftOrDeployedSettings(draftParts, draftOnly ? { policy: DRAFT_ONLY_APP_POLICY } : r)
			},
			hasDraft: r.draft != null,
			noDeployed: r.no_deployed === true
		}
	} else {
		// Variables / resources / schedules / triggers: one overlay GET yields
		// both sides, but the draft side is the editor's state shape while the
		// deployed side is the backend row — they diverge enough to make a raw
		// diff pure noise. Canonicalize both onto a shared field set (same shaping
		// the compare page's `getItemValue` applies) so only real changes show.
		const getter = OVERLAY_GETTERS[kind]
		if (!getter) {
			throw new Error(`Draft diff not supported for kind ${kind}`)
		}
		const { deployed, draft, hasDraft, noDeployed } = splitOverlay(await getter(workspace, path))
		// The agent editor's draft of a deployed agent omits its type, which deploying keeps.
		const draftWithType =
			kind === 'resource' && draft && !draft.resource_type && deployed?.resource_type
				? { ...draft, resource_type: deployed.resource_type }
				: draft
		return {
			deployed: draftOnly ? {} : canonicalizeDraftDiffValue(kind, deployed, false),
			draft: canonicalizeDraftDiffValue(kind, draftWithType, true),
			hasDraft,
			noDeployed
		}
	}
}

/**
 * Whether a draft's base is stale: the deployed version the draft forked from
 * (`draft_base`, text whatever the kind) no longer matches the current deployed
 * head — a newer version was deployed after the draft began, so deploying the
 * draft would silently revert it. The head is the deployed `hash` for scripts,
 * `version_id` for flows, the last of `versions` for apps (incl. raw). `r` is
 * the item fetched with `get_draft=true`.
 */
export function draftBaseIsStale(draftKind: UserDraftItemKind, r: any): boolean {
	const base = r?.draft_base
	if (base == null) return false
	const head =
		draftKind === 'script'
			? r.hash
			: draftKind === 'flow'
				? r.version_id
				: Array.isArray(r.versions)
					? r.versions[r.versions.length - 1]
					: undefined
	return head != null && String(head) !== base
}

/** Fetch-and-test wrapper over `draftBaseIsStale` for one draft item. Returns
 *  false for kinds without a base pointer and on fetch errors (warn, not block). */
export async function fetchDraftBaseStale(
	draftKind: UserDraftItemKind,
	path: string,
	workspace: string
): Promise<boolean> {
	try {
		if (draftKind === 'script') {
			const r = await ScriptService.getScriptByPath({ workspace, path, getDraft: true })
			return draftBaseIsStale(draftKind, r)
		}
		if (draftKind === 'flow') {
			const r = await FlowService.getFlowByPath({ workspace, path, getDraft: true })
			return draftBaseIsStale(draftKind, r)
		}
		if (draftKind === 'app' || draftKind === 'raw_app') {
			// The apps endpoint auto-detects a raw app and overlays its draft.
			const r = await AppService.getAppByPath({ workspace, path, getDraft: true })
			return draftBaseIsStale(draftKind, r)
		}
		return false
	} catch (e) {
		console.error(`Stale-draft check failed for ${draftKind}:${path}`, e)
		return false
	}
}

type RunnableOverlay = UserDraftOverlay & { hash?: string; version_id?: number }

async function reviewDraftTriggers(
	request: FlowTriggerReviewRequest,
	review: ReviewFlowTriggers | undefined,
	original: RunnableOverlay,
	read: () => Promise<RunnableOverlay>
): Promise<Trigger[] | DraftDeployResult> {
	const { kind, destination, triggers } = request
	if (!triggers.length) return []
	if (!review) {
		return {
			success: false,
			error: `This ${kind} has draft triggers. Open ${destination} in the ${kind} editor and click Deploy to choose which triggers to deploy with it.`
		}
	}
	const selected = await review(request)
	if (!selected) return { success: false, canceled: true }
	const latest = await read()
	if (
		latest.draft_saved_at !== original.draft_saved_at ||
		latest.version_id !== original.version_id ||
		latest.hash !== original.hash ||
		(!original.draft_saved_at &&
			JSON.stringify(latest.draft ?? latest) !== JSON.stringify(original.draft ?? original))
	) {
		return {
			success: false,
			error: `The ${kind} changed during review. Review it again before deploying.`
		}
	}
	return selected
}

// Keep the original with skip_draft_deletion until all saves settle. Only a
// first deployment can leave the draft at a separate storage path. On rename
// the server moves the draft, and a delete at the old path would follow it.
export async function keepFailedTriggerDraft(opts: {
	workspace: string
	itemKind: 'flow' | 'script'
	path: string
	storagePath: string
	firstDeploy: boolean
	draft: object
	failed: Trigger[]
}) {
	const { workspace, itemKind, path, storagePath, firstDeploy, draft, failed } = opts
	const query = { workspace, itemKind, path }
	const message = `${itemKind === 'flow' ? 'Flow' : 'Script'} ${path} deployed. ${failed.length} ${failed.length === 1 ? 'trigger failed' : 'triggers failed'} to deploy.`
	invalidateWorkspaceComparison(workspace)
	// A locked draft can skip an immediate save. Require a confirmed server
	// write before removing the only copy at the temporary path.
	let saved = false
	const unsubscribe = UserDraftDbSyncer.onSaved(query, () => (saved = true))
	try {
		const { deployed } = splitOverlay(draft)
		await UserDraftDbSyncer.save({
			...query,
			value: {
				...deployed,
				path,
				draft_path: undefined,
				draft_only: undefined,
				draft_base: undefined,
				version_id: undefined,
				skip_draft_deletion: undefined,
				draft_triggers: failed
			},
			immediate: true
		})
		if (
			!saved ||
			UserDraftDbSyncer.getConflict(query).conflict ||
			UserDraftDbSyncer.getState(query).failureMessage
		) {
			throw new Error('Could not save the remaining trigger changes.')
		}
		if (firstDeploy && path !== storagePath) {
			await UserDraftDbSyncer.save({ ...query, path: storagePath, value: null, immediate: true })
		}
		return {
			saved: true,
			error: `${message} Review the remaining changes in the ${itemKind} draft.`
		}
	} catch {
		return {
			saved: false,
			error: `${message} Could not save the remaining changes. Check the original draft before retrying.`
		}
	} finally {
		unsubscribe()
		invalidateWorkspaceDrafts(workspace)
	}
}

function timeOf(date: string | null | undefined): number | undefined {
	return date ? new Date(date).getTime() : undefined
}

/**
 * Promote a draft to deployed by replaying the editor's create/update call with
 * the stored draft value. The matching draft row is deleted server-side by the
 * create/update handler. Returns the same `{ success, error? }` shape as the
 * fork-merge `deployItem`, so callers can reuse the `deploymentStatus` pattern.
 */
export async function deployDraft(
	kind: DraftKind,
	path: string,
	workspace: string,
	opts: {
		draftOnly?: boolean
		rawApp?: boolean
		deploymentMessage?: string
		/** Scripts and flows: deploy with this user instead of the draft's; both unset runs the
		 *  item as whoever starts each run. */
		onBehalfOf?: { email: string | undefined; permissionedAs: string | undefined }
		/** Scripts and flows never deployed: create at this path instead of the draft's. */
		deployPath?: string
		/** A path chosen in session review applies only to the reviewed draft revision. */
		expectedFlowDraftAt?: string
		reviewFlowTriggers?: ReviewFlowTriggers
	} = {}
): Promise<DraftDeployResult> {
	const { draftOnly = false, rawApp = false, deploymentMessage, onBehalfOf, deployPath } = opts
	const identityOf = (d: { on_behalf_of_email?: string; on_behalf_of?: string }) =>
		onBehalfOf
			? { on_behalf_of_email: onBehalfOf.email, on_behalf_of: onBehalfOf.permissionedAs }
			: { on_behalf_of_email: d.on_behalf_of_email, on_behalf_of: d.on_behalf_of }

	async function deploySelectedTriggers(
		itemKind: 'flow' | 'script',
		destination: string,
		selected: Trigger[],
		draft: object
	): Promise<DraftDeployResult | undefined> {
		if (!selected.length) return
		const failed = await deployTriggers(
			selected,
			workspace,
			await isAdminIn(workspace),
			writable<string[]>([]),
			destination
		)
		if (!failed.length) return
		const { saved, error } = await keepFailedTriggerDraft({
			workspace,
			itemKind,
			path: destination,
			storagePath: path,
			firstDeploy: draftOnly,
			draft,
			failed
		})
		return { success: false, partial: saved ? 'retained' : 'original', error }
	}

	// Set when the branch found nothing to promote and wrote nothing. Success, because the item is
	// already at the value a deploy would have left it at and its stale draft state still wants
	// clearing — but a caller deploying one specific draft it showed the user has to be able to tell
	// that apart from having deployed it.
	let noop = false
	try {
		if (kind === 'raw_app' || (kind === 'app' && rawApp)) {
			// Raw apps bundle their source files and deploy via the raw-app
			// endpoints. Reached as `kind === 'raw_app'` (Review & Deploy) or
			// `kind === 'app'` + `rawApp` (editor). Must route here: the
			// visual-app branch would `updateApp` with no `value` (RawAppDraft
			// has none) and silently drop the draft's files.
			await deployRawAppDraft(workspace, path, deploymentMessage)
		} else if (kind === 'script') {
			const readScript = () => ScriptService.getScriptByPath({ workspace, path, getDraft: true })
			const r = (await readScript()) as any
			const d = r.draft ?? r
			// Drop editor-only / server-managed keys; deploy as a real (non-draft) version.
			// A draft seeded from the deployed script carries its `lock`, and the backend skips
			// the dependency job whenever `lock` is set, so the new content would keep the old lock.
			const {
				draft_triggers: draftTriggers,
				draft_only: _o,
				lock: _lock,
				lock_error_logs: _lockErrorLogs,
				...rest
			} = d
			const scriptPath = deployPath ?? d.path ?? path
			const selected = await reviewDraftTriggers(
				{
					kind,
					workspace,
					destination: scriptPath,
					triggers: runnableTriggerDrafts(draftTriggers),
					runnable: { schema: d.schema, ...identityOf(d) }
				},
				opts.reviewFlowTriggers,
				r,
				readScript
			)
			if (!Array.isArray(selected)) return selected
			// Deploy at the draft's path so a rename in the draft is honored (same as
			// the editor: createScript at the new path with parent_hash links lineage).
			const newHash = await ScriptService.createScript({
				workspace,
				requestBody: {
					...rest,
					...identityOf(rest),
					path: scriptPath,
					skip_draft_deletion: selected.length > 0 || undefined,
					parent_hash: r.hash,
					// The deployed script's: muting applies to it at once, so a draft's copy is stale.
					// Before the first deploy the draft's is the only one.
					ws_error_handler_muted:
						draftOnly || r.no_deployed ? rest.ws_error_handler_muted : r.ws_error_handler_muted,
					deployment_message: deploymentMessage,
					// Deploy the draft's on-behalf-of as-is; the backend resets it to the
					// deploying user without this flag, gated by can_preserve_on_behalf_of.
					preserve_on_behalf_of: identityOf(rest).on_behalf_of_email ? true : undefined
				}
			})
			const partial = await deploySelectedTriggers(kind, scriptPath, selected, {
				...d,
				...identityOf(d),
				parent_hash: newHash
			})
			if (partial) return partial
		} else if (kind === 'flow') {
			const readFlow = () => FlowService.getFlowByPath({ workspace, path, getDraft: true })
			const r = await readFlow()
			if (
				opts.expectedFlowDraftAt !== undefined &&
				(!r.no_deployed || r.draft_saved_at !== opts.expectedFlowDraftAt)
			) {
				return {
					success: false,
					error: 'The flow changed. Reopen the review before deploying.'
				}
			}
			const d = (r.draft ?? r) as Flow & { draft_path?: string; draft_triggers?: Trigger[] }
			const destination = deployPath ?? d.draft_path ?? d.path ?? path
			const selected = await reviewDraftTriggers(
				{
					kind,
					workspace,
					destination,
					triggers: runnableTriggerDrafts(d.draft_triggers),
					runnable: { schema: d.schema, ...identityOf(d) }
				},
				opts.reviewFlowTriggers,
				r,
				readFlow
			)
			if (!Array.isArray(selected)) return selected
			const value = d.value ? structuredClone(d.value) : d.value
			// With nothing deployed the server fills `r.value` from the draft itself.
			if (value) dropStaleStepLocks(value, draftOnly || r.no_deployed ? undefined : r.value)
			const requestBody = {
				// Deploy at the draft's intended path: flow/app/raw-app drafts keep the
				// user-typed path in `draft_path` (a never-deployed item is parked at a
				// synthetic `u/{user}/draft_{uuid}` storage key). The URL `path` stays
				// that storage key.
				path: destination,
				// A newly chosen path could hold another draft. We clear ours at its storage key.
				skip_draft_deletion: selected.length > 0 || !!opts.expectedFlowDraftAt || undefined,
				summary: d.summary ?? '',
				description: d.description ?? '',
				value,
				schema: d.schema,
				tag: d.tag,
				dedicated_worker: d.dedicated_worker,
				// The deployed flow's: muting applies to it at once, so a draft's copy is stale.
				// Before the first deploy the draft's is the only one.
				ws_error_handler_muted:
					draftOnly || r.no_deployed ? d.ws_error_handler_muted : r.ws_error_handler_muted,
				visible_to_runner_only: d.visible_to_runner_only,
				...identityOf(d),
				// Same as scripts and apps: the backend resets on_behalf_of_email to the
				// deploying user without this flag, gated by can_preserve_on_behalf_of.
				preserve_on_behalf_of: identityOf(d).on_behalf_of_email ? true : undefined,
				labels: d.labels,
				job_token_scopes: d.job_token_scopes,
				deployment_message: deploymentMessage
			}
			// Draft-only flows have NO flow row (they live solely in the
			// draft table), so they deploy via createFlow; a draft on a
			// deployed flow updates it.
			if (draftOnly) {
				await FlowService.createFlow({ workspace, requestBody })
			} else {
				await FlowService.updateFlow({ workspace, path, requestBody })
			}
			const partial = await deploySelectedTriggers(kind, destination, selected, {
				...d,
				...identityOf(d),
				value
			})
			if (partial) return partial
		} else if (kind === 'app') {
			// `raw_app` is handled above; only visual apps reach here.
			const r = (await AppService.getAppByPath({ workspace, path, getDraft: true })) as any
			// A visual-app draft is stored as the *bare* app value (grid/theme/...,
			// plus a `draft_path` when the path was renamed) — NOT wrapped in
			// { value, summary, policy } like script/flow drafts. So the deploy value
			// is the draft object itself; fall back to the deployed value when there's
			// no draft. The draft-only fields mirrored onto the App value (staged path,
			// summary, settings, fork base) are stripped from it and applied as the
			// app row's columns.
			const parts = classicAppDraftParts(r.draft ?? r.value ?? {})
			const appValue = parts.value as App
			const deployedPolicy = draftOnly ? DRAFT_ONLY_APP_POLICY : (r.policy as Policy)
			const settings = draftOrDeployedSettings(parts, draftOnly ? { policy: deployedPolicy } : r)
			// The runnable whitelist is rebuilt from the value being deployed: the deployed
			// policy's whitelist describes the previous value. Loaded lazily, as it pulls in the
			// app component tree.
			const { updatePolicy } = await import('$lib/components/apps/editor/appPolicy')
			const policy = await updatePolicy(
				appValue,
				withDraftPolicySettings(deployedPolicy, settings.policy)
			)
			const requestBody = {
				value: appValue,
				summary: parts.summary ?? r.summary ?? '',
				// An update states no mode: the Share dialog sets it, and the server keeps the
				// deployed one.
				policy: draftOnly ? policy : withoutSharedPolicySettings(policy),
				// Honor the draft's intended path; `draft_path` holds the user-typed path
				// for a never-deployed app parked at a `u/{user}/draft_{uuid}` storage key.
				path: parts.draftPath ?? r.path ?? path,
				// A deploy never writes the custom URL: the Share dialog sets it, and an update
				// without one keeps it.
				custom_path: undefined,
				labels: settings.labels,
				deployment_message: deploymentMessage,
				// Preserve the drafted on_behalf_of (the backend resets it to the deploying
				// user without this flag, gated by can_preserve_on_behalf_of).
				preserve_on_behalf_of: policy?.on_behalf_of ? true : undefined
			}
			// Same as flows: draft-only apps have no app row → create;
			// drafts on a deployed app update it.
			if (draftOnly) {
				await AppService.createApp({
					workspace,
					requestBody: { ...requestBody, ...iconField(settings.icon, false) }
				})
			} else {
				await AppService.updateApp({
					workspace,
					path,
					requestBody: { ...requestBody, ...iconField(settings.icon, true) }
				})
			}
		} else if (kind === 'variable') {
			const { deployed, draft: d } = splitOverlay(await OVERLAY_GETTERS.variable!(workspace, path))
			// VariableEditor's `VariableState` draft shape:
			// { path, variable: { value, is_secret, description }, value_valid_until?, labels?, wsSpecific }
			if (draftOnly) {
				await VariableService.createVariable({
					workspace,
					requestBody: {
						path: d.path ?? path,
						value: d.variable?.value ?? '',
						is_secret: !!d.variable?.is_secret,
						description: d.variable?.description ?? '',
						value_valid_until: d.value_valid_until,
						labels: d.labels,
						ws_specific: d.wsSpecific
					}
				})
			} else {
				await VariableService.updateVariable({
					workspace,
					path,
					requestBody: {
						path: d.path !== path ? d.path : undefined,
						// '' = untouched secret value; sending it would blank the secret.
						value: d.variable?.value === '' ? undefined : d.variable?.value,
						is_secret: d.variable?.is_secret,
						description: d.variable?.description,
						// `null` clears, absent keeps. Diffed against the deployed row by moment, since
						// an absent date in the draft means "no expiry", not "unchanged".
						value_valid_until:
							timeOf(deployed.value_valid_until) !== timeOf(d.value_valid_until)
								? (d.value_valid_until ?? null)
								: undefined,
						labels: d.labels,
						ws_specific: d.wsSpecific
					}
				})
			}
		} else if (kind === 'resource') {
			const overlay = await OVERLAY_GETTERS.resource!(workspace, path)
			// Adopt the row this promote is based on as the baseline for the delete below. Without one
			// the backend deletes unconditionally, so a draft saved between that read and the delete is
			// destroyed having never been deployed — a caller that only ever read through a listing has
			// no baseline of its own to supply. With it the delete is refused instead and the newer
			// draft survives, which is the recoverable outcome of the two. Only ever seeded, never
			// cleared: passing no timestamp drops whatever baseline the tab already held, which would
			// turn that same delete back into an unconditional one.
			if (overlay?.draft_saved_at) {
				UserDraftDbSyncer.recordRemoteSync(
					{ workspace, itemKind: kind, path },
					overlay.draft_saved_at
				)
			}
			const { deployed, draft: d, hasDraft } = splitOverlay(overlay)
			// ResourceEditor's `ResourceState` draft shape:
			// { path, description, args, resource_type?, labels?, wsSpecific }
			// The deployed row is a different shape (`value`, `ws_specific`, no `args` at all), and
			// `splitOverlay` hands it back as the draft side when the draft row has gone — deployed or
			// discarded from another tab between the listing and this click. Reading it as a draft is
			// what made `value: d.args ?? {}` replace a live resource with `{}`. Nothing to promote
			// then, so write nothing and fall through to the cleanup below, which clears the stale
			// local draft hint and the drafts listing. The item is already at the value a successful
			// deploy would have left it at, so this reports success rather than an error, matching
			// what the other kinds end up doing when their own draft is gone.
			if (!hasDraft) {
				noop = true
			} else if (draftOnly) {
				await ResourceService.createResource({
					workspace,
					requestBody: {
						path: d.path ?? path,
						value: d.args ?? {},
						description: d.description ?? '',
						resource_type: d.resource_type ?? deployed.resource_type,
						labels: d.labels,
						ws_specific: d.wsSpecific
					}
				})
			} else {
				// As for an app: an agent draft carries no identity, so the deployed one is kept (the
				// backend resets it to the deploying user without the flag, gated by
				// can_preserve_on_behalf_of).
				const agentObo =
					deployed.resource_type === 'ai_agent' ? deployed.value?.on_behalf_of : undefined
				await ResourceService.updateResource({
					workspace,
					path,
					requestBody: {
						path: d.path ?? path,
						value: agentObo ? { ...(d.args ?? {}), on_behalf_of: agentObo } : (d.args ?? {}),
						preserve_on_behalf_of: agentObo ? true : undefined,
						description: d.description ?? '',
						labels: d.labels,
						ws_specific: d.wsSpecific
					}
				})
			}
			// What shows a deployed agent reads it again on this, wherever the deploy came from.
			if (!noop && (d.resource_type ?? deployed?.resource_type) === 'ai_agent')
				markAgentWritten(workspace, d.path ?? path)
		} else if (kind === 'trigger_schedule') {
			const {
				draft: d,
				hasDraft,
				noDeployed
			} = splitOverlay(await OVERLAY_GETTERS.trigger_schedule!(workspace, path))
			if (!hasDraft && !noDeployed) return { success: true, noop: true }
			// The schedule editor's draft IS the cfg shape `saveScheduleFromCfg`
			// consumes — same save the editor's Deploy button runs.
			const ok = await saveScheduleFromCfg({ ...d, path: d.path ?? path }, !draftOnly, workspace)
			if (!ok) {
				return { success: false, error: 'Schedule save failed' }
			}
		} else if (kind in TRIGGER_SAVERS) {
			const getter = OVERLAY_GETTERS[kind]!
			const { draft: d } = splitOverlay(await getter(workspace, path))
			const isAdmin = await isAdminIn(workspace)
			const ok = await TRIGGER_SAVERS[kind]!(
				path,
				{ ...d, path: d.path ?? path },
				!draftOnly,
				workspace,
				isAdmin
			)
			if (!ok) {
				return { success: false, error: 'Trigger save failed' }
			}
		} else {
			return { success: false, error: `Deploy not supported for draft kind ${kind}` }
		}
		// Delete the draft at its STORAGE path (the row key, = the `path` arg).
		// Two reasons it must happen here for every kind that promoted something,
		// mirroring the editors' post-deploy `discardDraftAfterDeploy(draftPath)`:
		//  - Drawer kinds (variable / resource / triggers) aren't deleted by
		//    their create/update endpoints at all.
		//  - script/flow/app/raw_app DO delete server-side, but only the draft at
		//    the *deployed* path (`d.path`). A renamed draft_only item lives at a
		//    synthetic `u/{user}/draft_{uuid}` storage path ≠ `d.path`, so its
		//    draft row survives the deploy and keeps listing. Deleting the
		//    storage-path draft removes it (a no-op when the server already did).
		// Skipped when nothing was promoted: the read that set `noop` found no draft of this user's to
		// delete, so the only row this could reach is one written after it — destroying an edit that
		// was never deployed, and never even listed.
		let cleanupWarning: string | undefined
		if (!noop && kind === 'flow' && opts.expectedFlowDraftAt !== undefined) {
			const error = await removeFlowDraft(workspace, path)
			if (error) cleanupWarning = `The flow was deployed, but the original draft remains. ${error}`
		} else if (!noop) {
			await UserDraftDbSyncer.save({
				workspace,
				itemKind: kind,
				path,
				value: null,
				immediate: true
			})
		}
		// Mutated the workspace's Server Drafts — refresh every mounted reader.
		invalidateWorkspaceDrafts(workspace)
		// The DEPLOYED state moved: cached fork comparisons involving this
		// workspace (as fork or as parent) are no longer trustworthy. Draft-only
		// mutations skip this — they never move the deployed tally.
		invalidateWorkspaceComparison(workspace)
		// For script/flow/app the server-side delete bypasses UserDraftDbSyncer,
		// so the syncer-owned hint won't auto-clear — clear it explicitly.
		// (Idempotent: the drawer-kind delete above already cleared it.)
		if (!cleanupWarning) setLocalDraftHint(workspace, kind, path, false)
		if (cleanupWarning) return { success: true, cleanupWarning }
		return noop ? { success: true, noop: true } : { success: true }
	} catch (e: any) {
		return { success: false, error: apiErrorMessage(e) }
	}
}

/** Kind → editor save helper for the standalone trigger kinds, all sharing the
 * `(initialPath, cfg, edit, workspace, isAdmin?)` shape. The throwaway
 * `usedTriggerKinds` store only feeds the editors' kind-usage UI. */
const TRIGGER_SAVERS: Partial<
	Record<
		DraftKind,
		(
			initialPath: string,
			cfg: Record<string, any>,
			edit: boolean,
			workspace: string,
			isAdmin: boolean
		) => Promise<boolean>
	>
> = {
	trigger_http: (p, cfg, edit, ws, isAdmin) =>
		saveHttpRouteFromCfg(p, cfg, edit, ws, isAdmin, writable<string[]>([])),
	trigger_websocket: (p, cfg, edit, ws) =>
		saveWebsocketTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_postgres: (p, cfg, edit, ws) =>
		savePostgresTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_kafka: (p, cfg, edit, ws) =>
		saveKafkaTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_nats: (p, cfg, edit, ws) =>
		saveNatsTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_mqtt: (p, cfg, edit, ws) =>
		saveMqttTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_amqp: (p, cfg, edit, ws) =>
		saveAmqpTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_sqs: (p, cfg, edit, ws) =>
		saveSqsTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_gcp: (p, cfg, edit, ws) =>
		saveGcpTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_azure: (p, cfg, edit, ws) =>
		saveAzureTriggerFromCfg(p, cfg, edit, ws, writable<string[]>([])),
	trigger_email: (p, cfg, edit, ws, isAdmin) =>
		saveEmailTriggerFromCfg(p, cfg, edit, ws, isAdmin, writable<string[]>([]))
}

// The syncer also resolves for locked and rejected writes. Only a confirmed
// removal can take the draft out of a session's list.
async function removeFlowDraft(workspace: string, path: string): Promise<string | undefined> {
	const query = { workspace, itemKind: 'flow' as const, path }
	let removed = false
	const unsubscribe = UserDraftDbSyncer.onAnySaved((event) => {
		if (event.workspace === workspace && event.itemKind === 'flow' && event.path === path)
			removed = event.deleted
	})
	try {
		await UserDraftDbSyncer.save({ ...query, value: null, immediate: true })
		const pending = UserDraftDbSyncer.peekPending(query)
		if (removed && !pending) return
		// A refused delete must not retry on page hide. Preserve a newer edit.
		if (pending?.value === null) UserDraftDbSyncer.dropPending(query)
		return (
			UserDraftDbSyncer.getState(query).failureMessage ||
			'The draft may have changed. Reopen it before trying again.'
		)
	} catch (error) {
		return apiErrorMessage(error)
	} finally {
		unsubscribe()
	}
}

/**
 * Discard a draft. Draft-only items exist only as a draft-table row, so
 * deleting that row is the whole discard in every case. `save({ value: null })`
 * is the canonical "drop my draft for this path" POST.
 *
 * A legacy draft (workspace-level, `email IS NULL`) isn't owned by the authed
 * user, so the email-scoped syncer delete can't reach it. Discard it via a
 * direct `legacy` delete instead — then clear the local hint + invalidate as
 * the syncer path would.
 */
export async function discardDraft(
	kind: DraftKind,
	path: string,
	workspace: string,
	_draftOnly = false,
	legacy = false,
	// Batch callers pass false and invalidate once after the last discard —
	// per-item invalidation would refetch the whole draft list N times, with
	// overlapping responses able to land out of order.
	invalidate = true
): Promise<DeployResult> {
	try {
		if (legacy) {
			await DraftService.updateDraft({
				workspace,
				kind,
				path,
				requestBody: { value: null, legacy: true }
			})
			setLocalDraftHint(workspace, kind, path, false)
			if (invalidate) invalidateWorkspaceDrafts(workspace)
			return { success: true }
		}
		// postSave clears the syncer-owned `*` hint on the delete. `immediate`
		// so the await resolves after the POST lands — else it resolves at
		// enqueue time and the invalidate below refetches before the delete,
		// re-listing the just-discarded draft.
		if (kind === 'flow') {
			const error = await removeFlowDraft(workspace, path)
			if (error) return { success: false, error }
		} else {
			await UserDraftDbSyncer.save({
				workspace,
				itemKind: kind,
				path,
				value: null,
				immediate: true
			})
		}
		if (invalidate) invalidateWorkspaceDrafts(workspace)
		return { success: true }
	} catch (e: any) {
		return { success: false, error: apiErrorMessage(e) }
	}
}
