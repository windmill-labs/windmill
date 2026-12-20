import type { PickableProperties } from '../previousResults'

export type PickSource = {
	pickableProperties: PickableProperties | undefined
	/** The step is an error handler: the error object is pickable. */
	error: boolean
	/** Step id to summary. */
	summaries: Record<string, string | undefined>
	/** Path to value, `***` for a secret. Undefined until loaded. */
	variables: Record<string, string> | undefined
	/** Path to description. Undefined until loaded. */
	resources: Record<string, string> | undefined
	/** Earlier steps that may not have run by the time this one does (a branch this step is not
	 *  in): paths into their results read through `?.`. */
	optionalIds?: string[]
	/** The step input the list fills, where the flow could ask for it when it runs: offered with
	 *  the flow inputs as a pick that adds one of this name. */
	newFlowInput?: string
	/** What a step setting reads besides the flow's values (`result`, a loop's `all_iters`), name
	 *  to value, the value undefined while untested. Listed first, under `group`: whose result it
	 *  is depends on the setting. */
	stepResult?: StepResult
}

export type StepResult = { group: string; values: Record<string, unknown> }

/** A folder of the workspace's variables or resources: `u/admin`, `f/billing/eu`. */
export type PickFolder = { kind: 'variable' | 'resource'; path: string }

export type PickItem = {
	/** What a pick writes. */
	path: string
	/** Empty for the children of a browsed value: the header names their parent. */
	group: string
	subtitle?: string
	preview?: string
	/** Set when the value holds children: the token that lists them. */
	drill?: string
	/** The flow input `path` reads, which the pick adds first. */
	addsFlowInput?: string
	/** Set on a row standing for a folder of variables or resources: it writes nothing, and
	 *  opening it lists the folder. `path` is then only the row's key (`folderKey`). */
	folder?: PickFolder & { name: string; size: string }
}

export type PickList = {
	items: PickItem[]
	/** Set while the list shows the children of one value, or one folder. */
	browsing?: {
		path: string
		/** `2,000 items`, `4 keys`, `3 resources`. */
		size: string
		/** The token that lists this value among its siblings, `''` for the whole list. */
		up: string
		/** Nothing is typed after the separator: going up loses no text. */
		atSeparator: boolean
		/** The folder shown. Going up from it is `parentFolder`, not a token. */
		folder?: PickFolder
	}
	/** What the list leaves out, said under it. */
	note?: string
}

const MAX_ITEMS = 200
/** Keys of one browsed object. */
const MAX_KEYS = 100
/** Indices of one browsed array: a long one is reached by typing its index. */
const MAX_INDICES = 20
/** Keys listed under each step result before anything is typed. */
const FLAT_CHILDREN = 50
/** How far below a step result or flow input a bare word looks, and how many values it visits
 *  in all: the list is rebuilt on every keystroke. */
const NESTED_DEPTH = 4
const NESTED_BUDGET = 5000
const MAX_NESTED = 50

const IDENT = /^[A-Za-z_$][\w$]*$/

/** The expression path ending at the cursor, including an unclosed `["…` or `[12`. */
const TOKEN_BEFORE_CURSOR =
	/(?:[\w$]|\?\.|\.|\[\s*(?:\d+|"[^"]*"|'[^']*')\s*\])*(?:\[\s*(?:\d*|"[^"]*|'[^']*))?\??$/

/** The path around the cursor: what a pick replaces. The part after the cursor closes what the
 *  part before opened, so an editor's auto-closed `"]` or `]` is replaced too. */
export function tokenAround(
	text: string,
	offset: number
): { start: number; end: number; token: string } {
	const before = text.slice(0, offset).match(TOKEN_BEFORE_CURSOR)?.[0] ?? ''
	// A source can be changed with the caret anywhere in the field. Leaving the suffix
	// behind would turn a pick of results.a.net into results.a.net.a.gross.
	if (directInputSource(text)) return { start: 0, end: text.length, token: before }
	const rest = text.slice(offset)
	const quote = /\[\s*(["'])[^"']*$/.exec(before)?.[1]
	const after = quote
		? (rest.match(quote === '"' ? /^[^"]*"?\s*\]?/ : /^[^']*'?\s*\]?/)?.[0] ?? '')
		: /\[\s*\d*$/.test(before)
			? (rest.match(/^\d*\s*\]?/)?.[0] ?? '')
			: (rest.match(/^[\w$]*/)?.[0] ?? '')
	return { start: offset - before.length, end: offset + after.length, token: before }
}

function count(n: number, noun: string) {
	return `${n.toLocaleString('en-US')} ${noun}${n === 1 ? '' : 's'}`
}

function truncate(s: string, n = 60) {
	return s.length > n ? s.slice(0, n - 1) + '…' : s
}

function keyLabel(k: string) {
	return IDENT.test(k) ? k : JSON.stringify(k)
}

/** One line: `"Ada"`, `[3 items]`, `{ city, zip, … 12 keys }`. */
export function previewValue(v: unknown): string | undefined {
	if (v === undefined) return undefined
	if (v === null) return 'null'
	if (typeof v === 'string') return truncate(`"${v.replace(/\s+/g, ' ')}"`)
	if (Array.isArray(v)) return v.length ? `[${count(v.length, 'item')}]` : '[]'
	if (typeof v === 'object') {
		const keys = Object.keys(v)
		if (!keys.length) return '{}'
		const shown: string[] = []
		let width = 0
		for (const k of keys) {
			const label = keyLabel(k)
			if (shown.length && width + label.length > 32) break
			shown.push(truncate(label, 32))
			width += label.length + 2
		}
		const more = shown.length < keys.length ? `, … ${count(keys.length, 'key')}` : ''
		return `{ ${shown.join(', ')}${more} }`
	}
	return truncate(String(v))
}

function isContainer(v: unknown): v is Record<string, unknown> | unknown[] {
	return typeof v === 'object' && v !== null
}

function hasChildren(v: unknown) {
	return Array.isArray(v) ? v.length > 0 : isContainer(v) && Object.keys(v).length > 0
}

function sizeOf(v: Record<string, unknown> | unknown[]) {
	return Array.isArray(v) ? count(v.length, 'item') : count(Object.keys(v).length, 'key')
}

function looksLikeJson(v: unknown) {
	if (typeof v !== 'string') return false
	const s = v.trim()
	return (s.startsWith('{') && s.endsWith('}')) || (s.startsWith('[') && s.endsWith(']'))
}

const JSON_TEXT = 'Text holding JSON: JSON.parse it to read inside'

function append(base: string, key: string, index: boolean, optional: boolean) {
	if (index) return `${base}${optional ? '?.' : ''}[${key}]`
	if (IDENT.test(key)) return `${base}${optional ? '?.' : '.'}${key}`
	return `${base}${optional ? '?.' : ''}[${JSON.stringify(key)}]`
}

function drillToken(path: string, value: unknown, optional: boolean): string | undefined {
	if (!hasChildren(value)) return undefined
	if (Array.isArray(value)) return `${path}${optional ? '?.' : ''}[`
	return `${path}${optional ? '?.' : '.'}`
}

function roots(source: PickSource): Record<string, unknown> {
	const p = source.pickableProperties
	return {
		...source.stepResult?.values,
		flow_input: p?.flow_input,
		results: p?.priorIds,
		flow_env: p?.flow_env
	}
}

/** The filter that lists what `path` (`flow_input`, `results.a`, `flow_input.iter`) holds, or
 *  that value's own row while it is not known yet or holds nothing. */
export function browseToken(source: PickSource, path: string): string {
	const [root, ...keys] = path.split('.')
	let value: unknown = roots(source)[root]
	for (const key of keys) {
		value = isContainer(value) ? (value as Record<string, unknown>)[key] : undefined
	}
	const optional =
		root === 'results' && keys.length === 1 && !!source.optionalIds?.includes(keys[0])
	return drillToken(path, value, optional) ?? path
}

type Segment = { key: string; index: boolean; optional: boolean }
type Parsed = {
	root: string
	segments: Segment[]
	/** A separator ends the token: what follows it, possibly nothing, is a partial key. */
	tail?: { partial: string }
}

const SEGMENT =
	/(?:(\?\.|\.)([A-Za-z_$][\w$]*)|(\?\.)?\[\s*(\d+)\s*\]|(\?\.)?\[\s*(?:"([^"]*)"|'([^']*)')\s*\])/y

function parseToken(token: string): Parsed | undefined {
	const root = /^[A-Za-z_$][\w$]*/.exec(token)?.[0]
	if (!root) return undefined
	const segments: Segment[] = []
	SEGMENT.lastIndex = root.length
	let i = root.length
	for (let m = SEGMENT.exec(token); m; m = SEGMENT.exec(token)) {
		if (m[2] !== undefined) segments.push({ key: m[2], index: false, optional: m[1] === '?.' })
		else if (m[4] !== undefined) segments.push({ key: m[4], index: true, optional: !!m[3] })
		else segments.push({ key: m[6] ?? m[7], index: false, optional: !!m[5] })
		i = SEGMENT.lastIndex
	}
	const rest = token.slice(i)
	if (rest === '' || rest === '?') return { root, segments }
	const tail = /^(?:\?\.|\.)$|^(?:\?\.)?\[\s*(\d*)$|^(?:\?\.)?\[\s*["']([^"']*)["']?$/.exec(rest)
	if (!tail) return undefined
	return { root, segments, tail: { partial: tail[1] ?? tail[2] ?? '' } }
}

/** Only complete references have one source. A calculation keeps the editor's cursor behavior. */
export function directInputSource(
	expression: string,
	summaries?: PickSource['summaries'],
	loopDepth = 0
): string | undefined {
	const text = expression.trim()
	if (text.endsWith('?')) return
	const parsed = parseToken(text)
	if (!parsed || parsed.tail) return
	const { root, segments } = parsed
	const fields = segments.map(({ key, index }) => (index ? `[${key}]` : key))
	if (root === 'flow_input') {
		// Outside a loop, iter and iter_parent are ordinary user-defined inputs.
		const current = loopDepth > 0 && fields[0] === 'iter'
		const parent = loopDepth > 1 && fields[0] === 'iter_parent'
		if (current || parent) {
			if (fields.length === 1) return current ? 'Current iteration' : 'Parent iteration'
			if (fields[1] === 'value') {
				return [current ? 'Current item' : 'Parent item', ...fields.slice(2)].join(' › ')
			}
			if (fields[1] === 'index' && fields.length === 2) {
				return current ? 'Item index' : 'Parent item index'
			}
		}
		return ['Flow input', ...fields].join(' › ')
	}
	if (root !== 'results' || !fields.length) return
	const [step, ...path] = fields
	return [summaries?.[step] || `Step ${step}`, ...path].join(' › ')
}

/** Whether the children of `results.<id>` read through `?.`. */
function optionalChildren(source: PickSource, root: string, segments: { key: string }[]) {
	return (
		root === 'results' &&
		segments.length === 1 &&
		(source.optionalIds?.includes(segments[0].key) ?? false)
	)
}

function renderPath(source: PickSource, root: string, segments: Segment[]) {
	let path = root
	segments.forEach((s, i) => {
		const optional = s.optional || optionalChildren(source, root, segments.slice(0, i))
		path = append(path, s.key, s.index, optional)
	})
	return path
}

function arrayIndices(length: number, partial: string): number[] {
	if (!partial) return Array.from({ length: Math.min(length, MAX_INDICES) }, (_, i) => i)
	if (!/^\d+$/.test(partial)) return []
	const exact = Number(partial)
	const out = exact < length ? [exact] : []
	for (let i = 0; i < length && out.length < MAX_INDICES; i++) {
		if (i !== exact && String(i).startsWith(partial)) out.push(i)
	}
	return out
}

/** The pick adding `source.newFlowInput`, where the list reads flow inputs and has none of that
 *  name. Checked against what the list reads, not the flow's form: in a loop `flow_input.iter` is
 *  the iteration, which would shadow a flow input named `iter`. */
function newFlowInputItem(source: PickSource, group: string): PickItem | undefined {
	const name = source.newFlowInput
	const inputs = source.pickableProperties?.flow_input
	if (name === undefined || !isContainer(inputs) || Object.hasOwn(inputs, name)) return undefined
	return { path: append('flow_input', name, false, false), group, addsFlowInput: name }
}

/** `results.a.customer.na` or `results.a.customer.` → the children of `results.a.customer`
 *  whose key holds `na`; undefined when the token does not reach into a known value. */
function drill(source: PickSource, token: string): PickList | undefined {
	const parsed = parseToken(token)
	if (!parsed) return undefined
	const { root, tail } = parsed
	let segments = parsed.segments
	let partial: string
	if (tail) {
		partial = tail.partial
	} else {
		if (!segments.length) return undefined
		partial = segments[segments.length - 1].key
		segments = segments.slice(0, -1)
	}
	const all = roots(source)
	if (!(root in all)) return undefined
	let value: unknown = all[root]
	let parentValue: unknown = undefined
	for (const s of segments) {
		if (!isContainer(value)) return undefined
		parentValue = value
		value = (value as Record<string, unknown>)[s.key]
	}
	if (!isContainer(value)) return undefined

	const base = renderPath(source, root, segments)
	const optional = optionalChildren(source, root, segments)
	// Up from a step result or a flow input is the whole list, where it is a row of its own.
	const parent = segments.slice(0, -1)
	const up =
		segments.length <= 1
			? ''
			: (drillToken(
					renderPath(source, root, parent),
					parentValue,
					optionalChildren(source, root, parent)
				) ?? '')
	const browsing: PickList['browsing'] = {
		path: base,
		size: sizeOf(value),
		up,
		atSeparator: !!tail && tail.partial === ''
	}
	const items: PickItem[] = []
	let note: string | undefined
	const childItem = (key: string, index: boolean, child: unknown, subtitle?: string) => {
		const path = append(base, key, index, optional)
		return {
			path,
			group: '',
			subtitle: subtitle ?? (looksLikeJson(child) ? JSON_TEXT : undefined),
			preview: previewValue(child) ?? 'undefined',
			drill: drillToken(path, child, optionalChildren(source, root, [...segments, { key }]))
		}
	}
	if (Array.isArray(value)) {
		const indices = arrayIndices(value.length, partial)
		for (const i of indices) items.push(childItem(String(i), true, value[i]))
		if (value.length > MAX_INDICES && indices.length < value.length) {
			note = `Showing ${indices.length} of ${count(value.length, 'item')}. Type an index to reach another.`
		}
	} else {
		const needle = partial.toLowerCase()
		const summaries = root === 'results' && segments.length === 0 ? source.summaries : {}
		let matched = 0
		for (const [k, child] of Object.entries(value)) {
			const subtitle = summaries[k] || undefined
			if (needle && !k.toLowerCase().includes(needle) && !subtitle?.toLowerCase().includes(needle))
				continue
			matched++
			if (items.length < MAX_KEYS) items.push(childItem(k, false, child, subtitle))
		}
		if (matched > items.length) {
			note = `Showing ${items.length} of ${count(matched, 'key')}. Type to narrow.`
		}
		const name = root === 'flow_input' && !segments.length ? source.newFlowInput : undefined
		const added = name?.toLowerCase().includes(needle) ? newFlowInputItem(source, '') : undefined
		if (added) items.push(added)
	}
	return { items, browsing, note }
}

function matches(item: PickItem, parts: string[]) {
	if (parts.length === 0) return true
	const hay = `${item.path} ${item.subtitle ?? ''}`.toLowerCase()
	return parts.every((p) => hay.includes(p))
}

function stepIds(source: PickSource): string[] {
	const p = source.pickableProperties
	const ids = Object.keys(p?.priorIds ?? {})
	// The previous step first: it is the one most often reached for.
	if (p?.previousId && ids.includes(p.previousId)) {
		ids.splice(ids.indexOf(p.previousId), 1)
		ids.unshift(p.previousId)
	}
	return ids
}

function flatItems(source: PickSource, filtered: boolean): PickItem[] {
	const p = source.pickableProperties
	const items: PickItem[] = []
	const { group: localGroup = '', values: locals = {} } = source.stepResult ?? {}
	for (const [k, v] of Object.entries(locals)) {
		items.push({
			path: k,
			group: localGroup,
			preview: previewValue(v),
			drill: drillToken(k, v, false)
		})
		if (isContainer(v) && !Array.isArray(v)) {
			const entries = Object.entries(v)
			for (const [key, child] of filtered ? entries : entries.slice(0, FLAT_CHILDREN)) {
				const path = append(k, key, false, false)
				items.push({
					path,
					group: localGroup,
					preview: previewValue(child) ?? 'undefined',
					drill: drillToken(path, child, false)
				})
			}
		}
	}
	for (const [k, v] of Object.entries(p?.flow_input ?? {})) {
		const path = append('flow_input', k, false, false)
		items.push({
			path,
			group: 'Flow input',
			preview: previewValue(v),
			subtitle: looksLikeJson(v) ? JSON_TEXT : undefined,
			drill: drillToken(path, v, false)
		})
	}
	const added = newFlowInputItem(source, 'Flow input')
	if (added) items.push(added)
	for (const [k, v] of Object.entries(p?.flow_env ?? {})) {
		items.push({
			path: append('flow_env', k, false, false),
			group: 'Flow env',
			preview: previewValue(v)
		})
	}
	if (source.error) {
		for (const k of ['message', 'name', 'stack', 'step_id']) {
			items.push({ path: `error.${k}`, group: 'Error' })
		}
	} else if (p?.hasResume) {
		for (const k of ['resume', 'resumes', 'approvers']) {
			items.push({ path: k, group: 'Resume payloads' })
		}
	}
	for (const id of stepIds(source)) {
		const v = p?.priorIds[id]
		const base = append('results', id, false, false)
		const optional = source.optionalIds?.includes(id) ?? false
		const subtitle = source.summaries[id] || undefined
		items.push({
			path: base,
			group: 'Results',
			subtitle,
			preview: previewValue(v),
			drill: drillToken(base, v, optional)
		})
		if (isContainer(v) && !Array.isArray(v)) {
			const entries = Object.entries(v)
			for (const [k, child] of filtered ? entries : entries.slice(0, FLAT_CHILDREN)) {
				const path = append(base, k, false, optional)
				items.push({
					path,
					group: 'Results',
					subtitle,
					preview: previewValue(child) ?? 'undefined',
					drill: drillToken(path, child, false)
				})
			}
		}
	}
	// A workspace can hold hundreds of these: until something is typed, they are listed by folder.
	if (filtered) {
		for (const [path, value] of workspaceEntries(source, 'variable')) {
			items.push(workspaceItem('variable', path, value, 'Variables'))
		}
		for (const [path, value] of workspaceEntries(source, 'resource')) {
			items.push(workspaceItem('resource', path, value, 'Resources'))
		}
	} else {
		items.push(...folderRows(source, 'variable', '', 'Variables'))
		items.push(...folderRows(source, 'resource', '', 'Resources'))
	}
	return items
}

function workspaceEntries(source: PickSource, kind: PickFolder['kind']): [string, string][] {
	return Object.entries((kind === 'variable' ? source.variables : source.resources) ?? {})
}

/** A variable's value is its preview, a resource's description. */
function workspaceItem(kind: PickFolder['kind'], path: string, value: string, group: string) {
	return {
		path: `${kind}('${path}')`,
		group,
		preview: kind === 'variable' ? previewValue(value) : value ? truncate(value) : undefined
	}
}

/** The row key of a folder. */
export function folderKey(folder: PickFolder) {
	return `${folder.kind}('${folder.path}/`
}

/** The folder holding `folder`, undefined for a user's or a folder's own (`u/admin`, `f/billing`),
 *  which the whole list shows. */
export function parentFolder(folder: PickFolder): PickFolder | undefined {
	const parts = folder.path.split('/')
	return parts.length > 2 ? { kind: folder.kind, path: parts.slice(0, -1).join('/') } : undefined
}

/** The folders, then the items, directly in `folder`, `''` for the top. A top folder is a user's
 *  or a folder's own (`u/admin`, `f/billing`); below it, each path segment is one. */
function folderRows(
	source: PickSource,
	kind: PickFolder['kind'],
	folder: string,
	group: string
): PickItem[] {
	const prefix = folder ? `${folder}/` : ''
	const depth = folder ? 1 : 2
	const folders = new Map<string, number>()
	const items: [string, string][] = []
	for (const [path, value] of workspaceEntries(source, kind)) {
		if (!path.startsWith(prefix)) continue
		const parts = path.slice(prefix.length).split('/')
		if (parts.length > depth) {
			const sub = prefix + parts.slice(0, depth).join('/')
			folders.set(sub, (folders.get(sub) ?? 0) + 1)
		} else {
			items.push([path, value])
		}
	}
	// Users' folders before shared ones, as in the workspace's other folder lists.
	const userFirst = (p: string) => (p.startsWith('u/') ? 0 : 1)
	const paths = [...folders.keys()].sort(
		(a, b) => userFirst(a) - userFirst(b) || a.localeCompare(b)
	)
	return [
		...paths.map((path) => ({
			path: folderKey({ kind, path }),
			group,
			folder: {
				kind,
				path,
				name: path.slice(prefix.length),
				size: count(folders.get(path) ?? 0, kind)
			}
		})),
		...items
			.sort(([a], [b]) => a.localeCompare(b))
			.map(([path, value]) => workspaceItem(kind, path, value, group))
	]
}

function folderList(source: PickSource, folder: PickFolder): PickList {
	const rows = folderRows(source, folder.kind, folder.path, '')
	const inside = workspaceEntries(source, folder.kind).filter(([p]) =>
		p.startsWith(`${folder.path}/`)
	).length
	return {
		items: rows.slice(0, MAX_ITEMS),
		browsing: {
			path: folder.path,
			size: count(inside, folder.kind),
			up: '',
			atSeparator: true,
			folder
		},
		note:
			rows.length > MAX_ITEMS
				? `Showing ${MAX_ITEMS} of ${rows.length}. Type to narrow.`
				: undefined
	}
}

/** Values below the top-level keys of each flow input and step result whose own key holds the
 *  last word typed, breadth first: an array is looked into through its first item only. */
function nestedItems(source: PickSource, parts: string[]): PickItem[] {
	const p = source.pickableProperties
	const last = parts[parts.length - 1]
	type Node = { path: string; value: unknown; depth: number; subtitle?: string; opt: boolean }
	const queue: Node[] = []
	for (const [k, v] of Object.entries(source.stepResult?.values ?? {})) {
		queue.push({ path: k, value: v, depth: 0, opt: false })
	}
	for (const [k, v] of Object.entries(p?.flow_input ?? {})) {
		queue.push({ path: append('flow_input', k, false, false), value: v, depth: 1, opt: false })
	}
	for (const id of stepIds(source)) {
		queue.push({
			path: append('results', id, false, false),
			value: p?.priorIds[id],
			depth: 0,
			subtitle: source.summaries[id] || undefined,
			opt: source.optionalIds?.includes(id) ?? false
		})
	}
	const out: PickItem[] = []
	let budget = NESTED_BUDGET
	for (let q = 0; q < queue.length && budget > 0 && out.length < MAX_NESTED; q++) {
		const node = queue[q]
		if (!isContainer(node.value) || node.depth >= NESTED_DEPTH) continue
		const children: [string, unknown, boolean][] = Array.isArray(node.value)
			? node.value.length
				? [['0', node.value[0], true]]
				: []
			: Object.entries(node.value).map(([k, v]) => [k, v, false])
		for (const [key, value, index] of children) {
			if (--budget <= 0 || out.length >= MAX_NESTED) break
			const path = append(node.path, key, index, node.opt)
			const depth = node.depth + 1
			if (depth >= 2 && key.toLowerCase().includes(last)) {
				const hay = `${path} ${node.subtitle ?? ''}`.toLowerCase()
				if (parts.every((part) => hay.includes(part))) {
					out.push({
						path,
						group: 'Nested values',
						subtitle: node.subtitle ?? (looksLikeJson(value) ? JSON_TEXT : undefined),
						preview: previewValue(value) ?? 'undefined',
						drill: drillToken(path, value, false)
					})
				}
			}
			queue.push({ path, value, depth, subtitle: node.subtitle, opt: false })
		}
	}
	return out
}

/** What the dropdown lists for `filter`: the children of the value the filter reaches into when
 *  it is a path, otherwise every pick holding each space-separated part of the filter, then the
 *  nested values whose key holds the last part. With nothing typed, `folder` is listed if set:
 *  what is typed searches every variable and resource, wherever the list is. */
export function buildPickList(source: PickSource, filter: string, folder?: PickFolder): PickList {
	const trimmed = filter.trim()
	if (trimmed) {
		const drilled = drill(source, trimmed)
		if (drilled) return drilled
	} else if (folder) {
		return folderList(source, folder)
	}
	const parts = trimmed.toLowerCase().split(/\s+/).filter(Boolean)
	const shallow = flatItems(source, parts.length > 0).filter((item) => matches(item, parts))
	if (!parts.length) return { items: shallow.slice(0, MAX_ITEMS) }
	const seen = new Set(shallow.map((i) => i.path))
	const nested = nestedItems(source, parts).filter((i) => !seen.has(i.path))
	const tailStart = shallow.findIndex((i) => i.group === 'Variables' || i.group === 'Resources')
	const split = tailStart < 0 ? shallow.length : tailStart
	return {
		items: [...shallow.slice(0, split), ...nested, ...shallow.slice(split)].slice(0, MAX_ITEMS)
	}
}
