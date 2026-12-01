import { GranularAclService, type PrincipalAccess } from '$lib/gen'
import {
	covers,
	detectNeeds,
	neededByGrantee,
	neededByRunAs,
	type NeededUse,
	type Needs
} from './detectNeeds'

/** The item a grant was just made on, `kind` as grants take it: `raw_app` for a full-code app. */
export type ScannedItem = { kind: 'script' | 'flow' | 'app' | 'raw_app'; path: string }

/** Something a principal cannot open, as one row of the dialog. */
export type GapRow = {
	key: string
	kind: string
	path: string
	level: 'read' | 'write'
	/** What the item does with it and where: "Read in step a". */
	use: string
}

/** What the check after a grant found missing. Empty lists and no flag mean nothing to show. */
export type GrantCheck = {
	item: ScannedItem
	/** What the grantee can't open among what it reads when it runs or opens the item. */
	grantee: GapRow[]
	/** The account the item runs as, and what it can't open among what the item reads as it. */
	account?: { principal: string; rows: GapRow[] }
	/** An app whose policy names no account: its runnables fail for everyone. */
	noAccount: boolean
	/** It runs as whoever starts or opens it: an app in viewer mode, a script or flow with no
	 * account. */
	callerRuns: boolean
}

export function isScannable(kind: string): kind is ScannedItem['kind'] {
	return kind === 'script' || kind === 'flow' || kind === 'app' || kind === 'raw_app'
}

export function opensItem(kind: ScannedItem['kind']): boolean {
	return kind === 'app' || kind === 'raw_app'
}

export function hasGap(check: GrantCheck): boolean {
	return check.grantee.length > 0 || !!check.account?.rows.length || check.noAccount
}

/** `kind:path` of every item `access` reaches, to whether it can write it. */
export function heldOf(access: PrincipalAccess): Map<string, boolean> {
	return new Map(access.items.map((i) => [`${i.kind}:${i.path}`, i.write]))
}

/**
 * What is missing once `principal` holds read on `item`: what it reads that `principal` can't
 * open, and, when the item runs as an account, what that account can't open. `accountAccess` is
 * undefined when the caller may not read the account's access, which leaves that part unchecked.
 */
export function checkGrant(
	needs: Needs,
	item: ScannedItem,
	principal: string,
	access: PrincipalAccess,
	accountAccess: PrincipalAccess | undefined
): GrantCheck {
	const grantee = access.is_admin
		? []
		: gapRows(neededByGrantee(needs, principal).items, item, heldOf(access))
	const runner = needs.runs_as.type === 'account' ? needs.runs_as.principal : undefined
	const account =
		runner && runner !== principal && accountAccess && !accountAccess.is_admin
			? {
					principal: runner,
					rows: gapRows(neededByRunAs(needs, runner).items, item, heldOf(accountAccess))
				}
			: undefined
	return {
		item,
		grantee,
		account,
		noAccount: opensItem(item.kind) && needs.runs_as.type === 'account' && !runner,
		callerRuns: needs.runs_as.type === 'caller'
	}
}

/**
 * Scans `item` and checks it against `access`, what `principal` reaches once granted. The
 * account's access is read only when the item runs as one, and a refusal (a member may read
 * only their own access) leaves that part unchecked rather than failing the check.
 */
export async function runGrantCheck(
	workspace: string,
	item: ScannedItem,
	principal: string,
	access: PrincipalAccess
): Promise<GrantCheck> {
	const needs = await detectNeeds(workspace, item.kind === 'raw_app' ? 'app' : item.kind, item.path)
	const runner = needs.runs_as.type === 'account' ? needs.runs_as.principal : undefined
	const accountAccess =
		runner && runner !== principal
			? await GranularAclService.getPrincipalAccess({ workspace, principal: runner }).catch(
					() => undefined
				)
			: undefined
	return checkGrant(needs, item, principal, access, accountAccess)
}

/** Where the fix for `item`'s account is made: the run-as setting, or the app editor. */
export function runAsHref(item: ScannedItem): string {
	switch (item.kind) {
		case 'flow':
			return `/flows/edit/${item.path}?selected=settings-permissions`
		case 'script':
			return `/scripts/edit/${item.path}?metadata_open=true&settings_tab=permissions`
		case 'app':
			return `/apps/edit/${item.path}`
		case 'raw_app':
			return `/apps_raw/edit/${item.path}`
	}
}

/** The items among `items` that `held` does not cover, the scanned item itself left out. */
function gapRows(
	items: ReturnType<typeof neededByGrantee>['items'],
	item: ScannedItem,
	held: Map<string, boolean>
): GapRow[] {
	// A script and a flow can share a path, so only the item of the granted kind is left out.
	const itself = item.kind === 'raw_app' ? 'app' : item.kind
	return items
		.filter((i) => i.path !== item.path || i.kind !== itself)
		.filter((i) => !covers(held, i))
		.map((i) => ({
			key: `${i.kind}:${i.path}`,
			kind: i.kind,
			path: i.path,
			level: i.level,
			use: useLine(i.uses, item)
		}))
}

const VERBS = { write: 'Written', run: 'Started', read: 'Read' } as const
const STRENGTH = { read: 0, run: 1, write: 2 } as const

/** Where a source sits in `item`: the scan names it `<path>` or `<path> › <step, runnable or file>`. */
function where(source: string, item: ScannedItem, byViewer: boolean): string {
	const at = source.indexOf(' › ')
	const owner = at === -1 ? source : source.slice(0, at)
	const part = at === -1 ? undefined : source.slice(at + 3)
	if (owner !== item.path) {
		return part === undefined ? `in ${owner}` : `in step ${part} of ${owner}`
	}
	if (byViewer) return part === undefined ? 'by its frontend' : `by its frontend, in ${part}`
	if (part === undefined) {
		return item.kind === 'script'
			? 'in its code'
			: item.kind === 'flow'
				? 'in its inputs'
				: 'in the app'
	}
	return item.kind === 'flow'
		? `in step ${part}`
		: item.kind === 'script'
			? `in ${part}`
			: `in runnable ${part}`
}

/** What `item` does with something and where: "Written in step b; read in step a". */
export function useLine(uses: NeededUse[], item: ScannedItem): string {
	// A place that writes something reads it too, so it is said once, as a write.
	const strongest = new Map<string, NeededUse['access']>()
	for (const use of uses) {
		const place = where(use.source, item, use.reader === 'viewer')
		const seen = strongest.get(place)
		if (seen === undefined || STRENGTH[use.access] > STRENGTH[seen])
			strongest.set(place, use.access)
	}
	return (['write', 'run', 'read'] as const)
		.map((access) => ({
			verb: VERBS[access],
			places: [...strongest].filter(([, a]) => a === access).map(([place]) => place)
		}))
		.filter((group) => group.places.length)
		.map(({ verb, places }, i) => `${i ? verb.toLowerCase() : verb} ${places.join(', ')}`)
		.join('; ')
}
