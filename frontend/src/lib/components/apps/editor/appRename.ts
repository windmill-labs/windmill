import { parse, tokTypes as tt, type Token } from 'acorn'
import { escapeTemplateBackticks } from '$lib/utils/templateLiteral'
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
	'sendMessage',
	'openModal',
	'closeModal',
	'askNewResource'
]

/** Component fields that list component IDs to recompute. */
const ID_LIST_KEYS = [
	'onChange',
	'onSelect',
	'onToggle',
	'onFileChange',
	'onTabChange',
	'onNext',
	'onPrevious',
	'recomputeIds',
	'onOpenRecomputeIds',
	'onCloseRecomputeIds'
]

/** Component IDs to rename, old ID to new ID. */
type Renames = Map<string, string>

/** `[start, end)` of a reference, and the ID to write there. */
type Edit = [number, number, string]

/**
 * Renames each component of `renames` where JavaScript reads it: `id.x`, `id?.x`, `id[...]`,
 * a spread `...id.x`, and the ID argument of helpers like `setValue('id', ...)`. It works on
 * acorn's tokens, since strings, comments, regex and template literals hide `id.` from
 * anything simpler. A local variable named like the component is still renamed, which is why
 * the user confirms every change.
 */
export function renameIdInCode(code: string, renames: Renames): string {
	return applyEdits(code, referenceEdits(code, renames))
}

function applyEdits(text: string, edits: Edit[]): string {
	return edits.reduceRight((s, [start, end, to]) => s.slice(0, start) + to + s.slice(end), text)
}

/** The spans of `code` that name a component of `renames`, from a single parse. */
function referenceEdits(code: string, renames: Renames): Edit[] {
	// acorn's typings omit `value`, which every token carries (a name's text, a string's content).
	const tokens: (Token & { value?: any })[] = []
	try {
		// The parser, not the bare tokenizer: only it knows `await /re/` starts a regex.
		parse(code, {
			ecmaVersion: 'latest',
			allowReturnOutsideFunction: true,
			allowAwaitOutsideFunction: true,
			onToken: tokens
		})
	} catch {
		// Code being edited can be invalid: rename what was read before the error.
	}

	const edits: Edit[] = []
	tokens.forEach((t, i) => {
		if (t.type !== tt.name) return
		const prev = tokens[i - 1]?.type
		if (prev === tt.dot || prev === tt.questionDot) return
		const next = tokens[i + 1]?.type
		const to = renames.get(t.value)
		if (to && (next === tt.dot || next === tt.questionDot || next === tt.bracketL)) {
			edits.push([t.start, t.end, to])
		} else if (ID_HELPERS.includes(t.value) && next === tt.parenL) {
			const [a, b, c] = tokens.slice(i + 2, i + 5)
			const argTo = renames.get(a?.type === tt.string ? a.value : b?.value)
			if (!argTo) return
			if (a.type === tt.string) edits.push([a.start + 1, a.end - 1, argTo])
			else if (a.type === tt.backQuote && b.type === tt.template && c?.type === tt.backQuote)
				edits.push([b.start, b.end, argTo])
		}
	})
	return edits
}

/**
 * An input expression runs with `return ` prepended unless a line already starts with it
 * (`create_context_function_template`), so `{ k: a.x }` is an object, not a block. It is parsed
 * the same way.
 */
export function renameIdInExpression(expr: string, renames: Renames): string {
	if (expr.split('\n').some((line) => line.startsWith('return '))) {
		return renameIdInCode(expr, renames)
	}
	const prefix = 'return '
	const edits = referenceEdits(prefix + expr, renames).map(
		([start, end, to]): Edit => [start - prefix.length, end - prefix.length, to]
	)
	return applyEdits(expr, edits)
}

/**
 * Template text is stored raw and escaped by `escapeTemplateBackticks` before it runs, so it is
 * read the same way; the spans found in the escaped text are mapped back onto the raw text.
 */
export function renameIdInTemplate(template: string, renames: Renames): string {
	const escaped = escapeTemplateBackticks(template)
	// rawIndex[i] is the raw position of escaped[i]; escaping only inserts `\` before backticks.
	const rawIndex: number[] = []
	for (let i = 0; i < template.length; i++) {
		if (escaped !== template && template[i] === '`') rawIndex.push(i)
		rawIndex.push(i)
	}
	const edits = referenceEdits('`' + escaped + '`', renames).map(
		([start, end, to]): Edit => [rawIndex[start - 1], rawIndex[end - 2] + 1, to]
	)
	return applyEdits(template, edits)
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
	// Rewriting a literal continued with `\` removes a line: show the whole text then.
	if (a.length !== b.length) return [[before.trim(), after.trim()]]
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

	const renamers = {
		template: renameIdInTemplate,
		expression: renameIdInExpression,
		script: renameIdInCode
	}

	function rewriteText(
		node: any,
		key: string,
		kind: keyof typeof renamers,
		owner: string,
		where: string
	): void {
		const before: string = node[key]
		// Most texts name none of the IDs: skip parsing them. An escape can spell an ID
		// (`\u0061.x`, `open('\x7a')`), so texts with a backslash are always parsed.
		if (!before.includes('\\') && !renames.some(([from]) => before.includes(from))) return
		const after = renamers[kind](before, map)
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
			rewriteText(node, 'eval', 'template', owner, label(path, 'Data source'))
		}
		if ((type === 'eval' || type === 'evalv2') && typeof node.expr === 'string') {
			rewriteText(node, 'expr', 'expression', owner, label(path, 'Data source'))
		}
		if (node.language === 'frontend' && typeof node.content === 'string') {
			rewriteText(node, 'content', 'script', owner, label(path, 'Frontend script'))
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
		for (const key of ['refreshOn', 'suggestedRefreshOn']) {
			if (!Array.isArray(node[key])) continue
			for (const x of node[key]) {
				const to = map.get(x?.id)
				// Suggestions only feed the editor's hint list, so they follow without being listed.
				if (to && key === 'refreshOn') {
					changes.push({
						componentId: owner,
						where: 'refreshOn',
						before: `${x.id}.${x.key}`,
						after: `${to}.${x.key}`
					})
				}
			}
			if (apply) {
				node[key] = node[key].map((x: any) => (map.has(x?.id) ? { ...x, id: map.get(x.id) } : x))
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

	// Subcomponents have subgrids too: a modal action `g_1` keeps its content in `g_1-0`.
	for (const subgrid of Object.keys(app.subgrids ?? {})) {
		const rename = renames.find(([from]) => subgrid.startsWith(from + '-'))
		if (app.subgrids && rename) {
			app.subgrids[rename[1] + subgrid.slice(rename[0].length)] = app.subgrids[subgrid]
			delete app.subgrids[subgrid]
		}
	}
}
