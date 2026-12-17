import type { App } from '../types'
import { processSubcomponents } from '../utils'
import { allItems, findGridItem } from './appUtilsCore'

/** One reference to a renamed component, shown to the user before the rename applies. */
export type RenameChange = {
	/** The component (or background runnable) holding the reference. */
	componentId: string
	/** Which of its inputs holds it, e.g. `Data source` or `label`. */
	where: string
	before: string
	after: string
}

/** Frontend-script helpers whose first argument is a component ID string. */
const ID_HELPERS = [
	'setTab',
	'recompute',
	'getAgGrid',
	'setValue',
	'setSelectedIndex',
	'open',
	'close',
	'validate',
	'invalidate',
	'validateAll',
	'clearFiles',
	'sendMessage'
]

/** Component fields that list component IDs to recompute. */
const ID_LIST_KEYS = [
	'onChange',
	'onSelect',
	'onToggle',
	'recomputeIds',
	'onOpenRecomputeIds',
	'onCloseRecomputeIds'
]

/**
 * Renames component `from` to `to` where JavaScript reads it: `from.x`, `from?.x`,
 * `from[...]`, and the ID argument of helpers like `setValue('from', ...)`. The lookbehind
 * keeps `data.from.x` and `xfrom.y` untouched; a local variable named like the component is
 * still renamed, which is why the user confirms every change before it applies.
 */
export function renameIdInCode(code: string, from: string, to: string): string {
	const id = from.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
	return code
		.replace(new RegExp(`(?<![\\w$.])${id}(?=\\??\\.|\\[)`, 'g'), () => to)
		.replace(
			new RegExp(`(?<![\\w$.])(${ID_HELPERS.join('|')})(\\(\\s*)(['"\`])${id}\\3`, 'g'),
			(_m, fn, open, q) => `${fn}${open}${q}${to}${q}`
		)
}

/** Template text is literal outside `${...}`, so only the placeholders are rewritten. */
export function renameIdInTemplate(template: string, from: string, to: string): string {
	return template.replace(
		/\$\{([^}]*)\}/g,
		(_m, inner) => '${' + renameIdInCode(inner, from, to) + '}'
	)
}

function subcomponentRenames(app: App, oldId: string, newId: string): [string, string][] {
	const item = findGridItem(app, oldId)
	const renames: [string, string][] = [[oldId, newId]]
	if (item) {
		processSubcomponents(item.data, (c) => {
			if (c.id.startsWith(oldId + '_')) {
				renames.push([c.id, newId + c.id.slice(oldId.length)])
			}
		})
	}
	return renames
}

function changedLines(before: string, after: string): [string, string][] {
	const b = before.split('\n')
	const a = after.split('\n')
	return b.flatMap((line, i) => (line !== a[i] ? [[line.trim(), a[i].trim()]] : []))
}

function label(path: string[], fallback: string): string {
	const shown = path.filter(
		(p) => !['componentInput', 'configuration', 'fields', 'runnable', 'inlineScript'].includes(p)
	)
	return shown.join(' › ') || fallback
}

/**
 * Walks every input of the app and rewrites the references to the renamed components,
 * returning one change per rewritten line or ID. With `apply` false nothing is mutated.
 */
function rewriteReferences(app: App, renames: [string, string][], apply: boolean): RenameChange[] {
	const map = new Map(renames)
	const changes: RenameChange[] = []

	const renameCode = (code: string, template: boolean) =>
		renames.reduce(
			(acc, [from, to]) =>
				template ? renameIdInTemplate(acc, from, to) : renameIdInCode(acc, from, to),
			code
		)

	function rewriteText(
		node: any,
		key: string,
		template: boolean,
		owner: string,
		where: string
	): void {
		const before: string = node[key]
		const after = renameCode(before, template)
		if (after === before) return
		for (const [b, a] of changedLines(before, after)) {
			changes.push({ componentId: owner, where, before: b, after: a })
		}
		if (apply) node[key] = after
	}

	function walk(node: any, path: string[], owner: string, root: boolean): void {
		if (Array.isArray(node)) {
			node.forEach((el, i) => walk(el, [...path, String(i)], owner, false))
			return
		}
		if (!node || typeof node !== 'object') return

		if (!root && typeof node.id === 'string' && /component$/.test(node.type ?? '')) {
			owner = node.id
			path = []
		}

		const type = node.type
		if ((type === 'template' || type === 'templatev2') && typeof node.eval === 'string') {
			rewriteText(node, 'eval', true, owner, label(path, 'Data source'))
		}
		if ((type === 'eval' || type === 'evalv2') && typeof node.expr === 'string') {
			rewriteText(node, 'expr', false, owner, label(path, 'Data source'))
		}
		if (node.language === 'frontend' && typeof node.content === 'string') {
			rewriteText(node, 'content', false, owner, label(path, 'Frontend script'))
		}
		if (type === 'connected' && node.connection) {
			const to = map.get(node.connection.componentId)
			if (to) {
				const p = node.connection.path ? '.' + node.connection.path : ''
				changes.push({
					componentId: owner,
					where: label(path, 'Data source'),
					before: node.connection.componentId + p,
					after: to + p
				})
				if (apply) node.connection.componentId = to
			}
		}
		if (apply && Array.isArray(node.connections)) {
			for (const c of node.connections) {
				const to = map.get(c?.componentId)
				if (to) c.componentId = to
			}
		}
		if (apply) {
			for (const key of ['refreshOn', 'suggestedRefreshOn']) {
				if (Array.isArray(node[key])) {
					node[key] = node[key].map((x: any) => (map.has(x?.id) ? { ...x, id: map.get(x.id) } : x))
				}
			}
		}
		for (const key of ID_LIST_KEYS) {
			if (!Array.isArray(node[key])) continue
			node[key].forEach((x: unknown, i: number) => {
				const to = typeof x === 'string' ? map.get(x) : undefined
				if (!to) return
				changes.push({ componentId: owner, where: key, before: x as string, after: to })
				if (apply) node[key][i] = to
			})
		}

		for (const [k, v] of Object.entries(node)) {
			// A static or user value is data, not something that reads other components.
			if (k === 'value' && (type === 'static' || type === 'user')) continue
			if (k === 'schema' || k === 'lock' || ID_LIST_KEYS.includes(k)) continue
			if (v && typeof v === 'object') walk(v, [...path, k], owner, false)
		}
	}

	for (const item of allItems(app.grid, app.subgrids)) {
		walk(item.data, [], item.id, true)
	}
	app.hiddenInlineScripts?.forEach((script, i) => walk(script, [], `bg_${i}`, true))
	return changes
}

/** The references a rename of `oldId` to `newId` would rewrite, without changing the app. */
export function planAppComponentRename(app: App, oldId: string, newId: string): RenameChange[] {
	return rewriteReferences(app, subcomponentRenames(app, oldId, newId), false)
}

/** Renames component `oldId` and its subcomponents, its subgrids, and every reference to them. */
export function renameAppComponent(app: App, oldId: string, newId: string): void {
	const item = findGridItem(app, oldId)
	if (!item) return
	const renames = subcomponentRenames(app, oldId, newId)

	rewriteReferences(app, renames, true)

	item.data.id = newId
	item.id = newId
	processSubcomponents(item.data, (c) => {
		const to = renames.find(([from]) => from === c.id)?.[1]
		if (to) c.id = to
	})

	for (const subgrid of Object.keys(app.subgrids ?? {})) {
		if (app.subgrids && subgrid.startsWith(oldId + '-')) {
			app.subgrids[newId + subgrid.slice(oldId.length)] = app.subgrids[subgrid]
			delete app.subgrids[subgrid]
		}
	}
}
