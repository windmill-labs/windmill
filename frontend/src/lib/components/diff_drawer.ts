import { diffLines } from 'diff'
import type { Script } from '$lib/gen'
import { scriptLangToEditorLang } from '$lib/scripts'
import { cleanValueProperties, replaceFalseWithUndefined, type Value } from '$lib/utils'
import { orderedYamlStringify } from '$lib/utils/orderedYaml'

export function prepareDiff(data: Value, isFlow = false) {
	const metadata = cleanValueProperties(replaceFalseWithUndefined(data))
	// Locks are written at deploy and missing from drafts, and a step's `assets` are inferred
	// whenever the step is opened: either would show as a change nobody made.
	delete metadata.lock
	if (isFlow) {
		delete metadata.version_id
		if (metadata.value) {
			metadata.value = JSON.parse(
				JSON.stringify(metadata.value, (k, v) =>
					k === 'assets' || k === 'lock' || k === 'lock_error_logs' ? undefined : v
				)
			)
		}
	}
	const content = metadata['content']
	if (content !== undefined) metadata['content'] = 'check content diff'
	return {
		lang: data.language ? scriptLangToEditorLang(data.language as Script['language']) : undefined,
		content,
		metadata: orderedYamlStringify(metadata)
	}
}

export function countDiffLines(before: string, after: string) {
	const changes = diffLines(before, after, { timeout: 50 })
	if (!changes) return undefined
	let added = 0
	let removed = 0
	for (const change of changes) {
		if (change.added) added += change.count
		if (change.removed) removed += change.count
	}
	return { added, removed }
}

export type DiffSummary = { counts: ReturnType<typeof countDiffLines> }

export function diffMenuLabel({ counts }: DiffSummary) {
	return counts ? `Diff +${counts.added} −${counts.removed}` : 'Diff'
}

export function summarizeDiff(
	before: { metadata: string; content?: string },
	after: { metadata: string; content?: string }
): DiffSummary | undefined {
	const contentChanged = before.content !== after.content
	const metadataChanged = before.metadata !== after.metadata
	if (!contentChanged && !metadataChanged) return undefined

	const content = contentChanged
		? countDiffLines(before.content ?? '', after.content ?? '')
		: { added: 0, removed: 0 }
	const metadata = metadataChanged
		? countDiffLines(before.metadata, after.metadata)
		: { added: 0, removed: 0 }
	return {
		counts:
			content && metadata
				? { added: content.added + metadata.added, removed: content.removed + metadata.removed }
				: undefined
	}
}

export type DiffVersionOption = {
	/** Opaque to the drawer — a script hash, a flow version id, an app version id. */
	id: string
	/** Identifies the version: its number and hash. Carries the weight in the list. */
	label: string
	/** Who deployed it, and when — rendered under the label in secondary text, so the
	 *  version reads first and the attribution second. */
	subtitle?: string
	/** The version currently deployed. */
	isHead?: boolean
}

/** How many deployed versions the diff picker asks for at a time. The history endpoints
 *  still answer whole when nobody asks — the panels and the CLI read them that way — so
 *  this is the picker's own appetite, not their default. */
export const VERSION_PAGE_SIZE = 20

/** Offers an AI review of the shown change, for a diff of a draft against its deployed version. */
export type DiffAiReview = {
	workspaceId: string
	kind: string
	path: string
	/** Never deployed: the left side is a placeholder, not a version. */
	added?: boolean
}

export type DiffDrawerDiff =
	| {
			mode: 'normal'
			deployed: Value
			/** Names the deployed side, e.g. `Deployed d2154d55 by bob`. The version
			 *  identity is stripped from the displayed metadata, so without this the
			 *  reader cannot tell what their draft is being compared against. */
			deployedLabel?: string
			/** Deployed versions the reader can compare against, newest first. The
			 *  drawer only renders the picker; each editor supplies its own list and
			 *  fetcher because scripts, flows and apps identify versions differently. */
			versions?: DiffVersionOption[]
			/** Loads one version's payload. Returning `undefined` leaves the current
			 *  comparison in place rather than blanking the diff. */
			loadVersion?: (id: string) => Promise<Value | undefined>
			/** Fetches the next, older page of `versions`. `versions` holds one page so the
			 *  drawer opens without waiting on a path a pipeline has deployed thousands of
			 *  times; the reader asks for the rest. Returning nothing ends the list. */
			loadMoreVersions?: () => Promise<DiffVersionOption[] | undefined>
			/** Moves the draft's base to the head and keeps its content, rendered as a
			 *  header action so the user takes the latest with the diff in front of them.
			 *  Called with the version the drawer is showing as head (from `versions`), so
			 *  the base adopted is the one the reader just looked at. */
			onTakeLatest?: (head?: string) => void | Promise<void>
			/** The version the draft forked from. The drawer offers `onTakeLatest` only
			 *  while it differs from the head, and passes that head to it. */
			draftBase?: string
			/** The version the deployed payload passed here came from, used as the head when
			 *  no `versions` list loaded. Without either, the drawer cannot tell whether the
			 *  draft is behind and offers nothing. */
			deployedHead?: string
			draft?: Value | undefined
			current: Value
			defaultDiffType?: 'deployed' | 'draft'
			button?: { text: string; onClick: () => void }
			aiReview?: DiffAiReview
	  }
	| {
			mode: 'simple'
			original: Value
			current: Value
			title: string
			button?: { text: string; onClick: () => void }
			aiReview?: DiffAiReview
	  }

export interface DiffDrawerI {
	/** Pass the token from `beginOpening` to continue that opening; called without one,
	 *  the drawer claims a fresh opening, so any reuse invalidates a fetch still in
	 *  flight rather than being overwritten by it. */
	openDrawer: (token?: number) => void
	closeDrawer: () => void
	/** Takes the opening's token on the same terms as `openDrawer`. */
	setDiff: (diff: DiffDrawerDiff, token?: number) => void
	/** Claim the drawer for one opening. Filling it takes awaited fetches, and a path
	 *  change remounts the editor while this drawer stays, so the token lives here: an
	 *  editor checks `ownsOpening` before every write and drops the opening it started
	 *  when it goes away. */
	beginOpening: () => number
	ownsOpening: (token: number) => boolean
	/** Drop that opening and, when it still owns the drawer, what it put on screen. */
	abandonOpening: (token: number) => void
}
