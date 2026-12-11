import { get, writable } from 'svelte/store'
import { LabelService, type Label, type LabelColor, type LabelGroup } from '$lib/gen'

type LabelColorMap = Record<string, LabelColor>

export interface WorkspaceLabels {
	workspace: string
	labels: Label[]
	groups: LabelGroup[]
	/** The color each label renders in: its own, or else its group's. */
	colors: LabelColorMap
	/** The group of each grouped label. */
	groupOf: Record<string, string>
}

/** The labels of one group, or the ungrouped ones when `group` is absent. */
export interface LabelSection {
	group?: LabelGroup
	labels: Label[]
}

/**
 * Colors are workspace-scoped, but a label chip is handed a name and nothing
 * else — a run row, an inherited-labels list, a picker in a session targeting
 * another workspace. Keeping the workspace in the cached value lets every read
 * check it, so a chip rendered for a workspace we have not loaded falls back to
 * the default color instead of borrowing the navigation workspace's.
 */
const cache = writable<Record<string, WorkspaceLabels>>({})

export const labelCache = { subscribe: cache.subscribe }

/**
 * Counts the loads started per workspace so a response that lost the race is
 * dropped rather than overwriting a newer one. Without it, a slow request for
 * workspace A finishing after a fast one for A leaves the older list in place.
 */
const generation: Record<string, number> = {}

function toEntry(workspace: string, labels: Label[], groups: LabelGroup[]): WorkspaceLabels {
	const groupColors: LabelColorMap = {}
	for (const g of groups) {
		if (g.color != undefined) {
			groupColors[g.name] = g.color
		}
	}
	const colors: LabelColorMap = {}
	const groupOf: Record<string, string> = {}
	for (const l of labels) {
		if (l.group != undefined) {
			groupOf[l.name] = l.group
		}
		const color = l.color ?? (l.group != undefined ? groupColors[l.group] : undefined)
		if (color != undefined) {
			colors[l.name] = color
		}
	}
	return { workspace, labels, groups, colors, groupOf }
}

export async function loadLabelRegistry(
	workspace: string,
	force = false
): Promise<WorkspaceLabels> {
	const cached = get(cache)[workspace]
	if (!force && cached != undefined) {
		return cached
	}
	const started = (generation[workspace] = (generation[workspace] ?? 0) + 1)
	const [labels, groups] = await Promise.all([
		LabelService.listLabels({ workspace }),
		LabelService.listLabelGroups({ workspace })
	])
	const entry = toEntry(workspace, labels, groups)
	if (started !== generation[workspace]) {
		// A newer load for this workspace already landed; keep what it wrote.
		return get(cache)[workspace] ?? entry
	}
	cache.update((c) => ({ ...c, [workspace]: entry }))
	return entry
}

export async function loadLabels(workspace: string, force = false): Promise<Label[]> {
	return (await loadLabelRegistry(workspace, force)).labels
}

/** Drops a workspace's entry so the next read refetches. */
export function invalidateLabels(workspace: string): void {
	generation[workspace] = (generation[workspace] ?? 0) + 1
	cache.update((c) => {
		const { [workspace]: _dropped, ...rest } = c
		return rest
	})
}

/**
 * `undefined` both when the label has no color and when that workspace is not
 * loaded — the caller renders the default in either case.
 */
export function labelColorOf(
	entries: Record<string, WorkspaceLabels>,
	workspace: string | undefined,
	name: string
): LabelColor | undefined {
	if (workspace == undefined) {
		return undefined
	}
	return entries[workspace]?.colors[name]
}

export function labelGroupOf(
	entries: Record<string, WorkspaceLabels>,
	workspace: string | undefined,
	name: string
): string | undefined {
	if (workspace == undefined) {
		return undefined
	}
	return entries[workspace]?.groupOf[name]
}

/**
 * Whether a name typed for a new group is already an existing group's. The forms refuse it:
 * saving such a "new" group would write into the existing one and recolor it.
 */
export function isExistingGroupName(groups: LabelGroup[], name: string | undefined): boolean {
	const trimmed = name?.trim()
	return trimmed != undefined && groups.some((g) => g.name === trimmed)
}

/** A label as tooltips name it: with its group, when it has one. */
export function labelWithGroup(
	entries: Record<string, WorkspaceLabels>,
	workspace: string | undefined,
	name: string
): string {
	const group = labelGroupOf(entries, workspace, name)
	return group == undefined ? name : `${name} (${group})`
}

/** Each group with its labels, in name order, then the ungrouped labels. */
export function labelSections(labels: Label[], groups: LabelGroup[]): LabelSection[] {
	const sections: LabelSection[] = groups.map((group) => ({
		group,
		labels: labels.filter((l) => l.group === group.name)
	}))
	const ungrouped = labels.filter((l) => l.group == undefined)
	if (ungrouped.length > 0) {
		sections.push({ labels: ungrouped })
	}
	return sections
}

/**
 * Writes the label's color and group as given: `undefined` clears either. Returns the
 * workspace's labels as they stand after the write.
 */
export async function saveLabel(
	workspace: string,
	name: string,
	settings: { color: LabelColor | undefined; group: string | undefined }
): Promise<Label[]> {
	await LabelService.updateLabel({
		workspace,
		requestBody: { name, color: settings.color ?? null, group: settings.group ?? null }
	})
	return await loadLabels(workspace, true)
}

/**
 * Creates the group, or updates it when `previousName` names an existing one, then moves
 * labels in and out of it. A label moved in loses its own color and shows the group's: the
 * one it had was picked outside the group, most often the blue an ungrouped new label gets.
 */
export async function saveLabelGroup(
	workspace: string,
	group: { previousName?: string; name: string; color: LabelColor | undefined },
	members: { added: string[]; removed: string[] }
): Promise<void> {
	if (group.previousName == undefined) {
		await LabelService.createLabelGroup({
			workspace,
			requestBody: { name: group.name, color: group.color }
		})
	} else {
		await LabelService.updateLabelGroup({
			workspace,
			requestBody: { name: group.previousName, new_name: group.name, color: group.color ?? null }
		})
	}
	try {
		await Promise.all([
			...members.added.map((name) =>
				LabelService.updateLabel({
					workspace,
					requestBody: { name, group: group.name, color: null }
				})
			),
			...members.removed.map((name) =>
				LabelService.updateLabel({ workspace, requestBody: { name, group: null } })
			)
		])
	} finally {
		// The group itself is saved by now, so the list shows it even when a move failed.
		await loadLabelRegistry(workspace, true).catch(() => {})
	}
}

export async function deleteLabelGroup(workspace: string, name: string): Promise<void> {
	await LabelService.deleteLabelGroup({ workspace, requestBody: { name } })
	await loadLabelRegistry(workspace, true)
}
