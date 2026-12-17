/**
 * Multi-selection state for the Home page, shared by the flat list and the tree
 * view. `ItemsList` owns the instance and publishes it through context; each
 * `Item` reads it to render its row's selection affordance, so the state doesn't
 * have to be threaded through `TreeViewRoot`/`TreeView`.
 */
import { getContext, setContext } from 'svelte'
import { MultiSelection } from '../common/table/multiSelection.svelte'
import { isOwner } from '$lib/utils'
import { effectivePath } from './treeViewUtils'
import { asAppIcon, type AppIcon } from '$lib/components/apps/appIcon'
import type { UserExt } from '$lib/stores'

/** A raw app is not a kind of its own here: the listing returns it as an `app`
 * row carrying `raw_app`, which every action addresses through `BulkItem.rawApp`
 * (only the draft overlay distinguishes the two). */
export type BulkKind = 'script' | 'flow' | 'app' | 'agent'

/** The flattened row facts every bulk action needs, snapshotted at selection
 * time so an action still knows what it is acting on after the list reloads. */
export type BulkItem = {
	key: string
	kind: BulkKind
	/** Storage path — what every API call addresses. */
	path: string
	/** What the row shows: a draft-only item is parked at a generated path but
	 * named by the path typed in the editor. */
	displayPath: string
	summary: string
	canWrite: boolean
	owner: boolean
	archived: boolean
	draftOnly: boolean
	/** The authed user has a draft at this path (the listing only flags their own). */
	isDraft: boolean
	/** A draft-only item whose draft is a legacy (owner-less) row, which only a
	 * `legacy` delete reaches. */
	legacyDraft: boolean
	rawApp: boolean
	icon?: AppIcon
}

type RawItem = {
	type?: string
	path: string
	summary?: string
	canWrite?: boolean
	archived?: boolean
	draft_only?: boolean | null
	draft_path?: string | null
	is_draft?: boolean
	draft_users?: { username?: string | null }[] | null
	raw_app?: boolean
	icon?: unknown
}

/** Row identity for selection. Deliberately hash-free: archiving or renaming
 * mints a new script hash, and a key that moved would orphan the selection. */
export function bulkKey(item: { type?: string; path: string }): string {
	return `${item.type}/${item.path}`
}

export function toBulkItem(
	item: RawItem,
	user: UserExt | undefined,
	workspace: string | undefined
): BulkItem {
	return {
		key: bulkKey(item),
		kind: (item.type ?? 'script') as BulkKind,
		path: item.path,
		displayPath: effectivePath(item),
		summary: item.summary ?? '',
		canWrite: item.canWrite ?? false,
		owner: isOwner(item.path, user, workspace),
		archived: item.archived ?? false,
		draftOnly: !!item.draft_only,
		isDraft: !!item.is_draft,
		legacyDraft:
			!!item.draft_only && item.draft_users?.length === 1 && item.draft_users[0]?.username == null,
		rawApp: !!item.raw_app,
		icon: asAppIcon(item.icon)
	}
}

/** The page's selection: offered once `ItemsList` knows the user may act on it. */
export class HomeSelection extends MultiSelection<BulkItem> {
	constructor() {
		super()
		// Never to an operator, and not on the embedded read-only variants of the list.
		this.available = false
	}
}

const HOME_SELECTION_KEY = 'homeSelection'

export function setHomeSelection(selection: HomeSelection): void {
	setContext(HOME_SELECTION_KEY, selection)
}

export function getHomeSelection(): HomeSelection | undefined {
	return getContext<HomeSelection | undefined>(HOME_SELECTION_KEY)
}
