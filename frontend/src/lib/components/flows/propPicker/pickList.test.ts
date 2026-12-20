import { describe, expect, it } from 'vitest'
import {
	browseToken,
	buildPickList,
	directInputSource,
	parentFolder,
	previewValue,
	tokenAround,
	type PickSource
} from './pickList'

const items = Array.from({ length: 2000 }, (_, i) => ({ sku: `s${i}` }))
const big = Object.fromEntries(Array.from({ length: 300 }, (_, i) => [`k${i}`, i]))

function source(extra: Partial<PickSource> = {}): PickSource {
	return {
		pickableProperties: {
			flow_input: { customer: { address: { city: 'Paris' } }, n: 1 },
			priorIds: {
				a: {
					customer: { address: { city: 'Lyon', zip: '69000' } },
					'first name': 'Ada',
					'x-id': 7,
					'1abc': null,
					payload: '{"id":1}',
					tags: [],
					items: [{ sku: 'A' }, { sku: 'B' }]
				},
				list: items,
				big,
				loop: [{ ok: true }, { ok: false }]
			},
			previousId: 'a',
			hasResume: false
		},
		error: false,
		summaries: { a: 'Fetch customer' },
		variables: undefined,
		resources: undefined,
		...extra
	}
}

it('names only the iteration arguments that an enclosing loop supplies', () => {
	const source = 'flow_input.iter.value.city'
	expect(directInputSource(source)).toBe('Flow input › iter › value › city')
	expect(directInputSource(source, undefined, 1)).toBe('Current item › city')
	expect(directInputSource('flow_input.iter_parent.value', undefined, 1)).toBe(
		'Flow input › iter_parent › value'
	)
	expect(directInputSource('flow_input.iter_parent.value', undefined, 2)).toBe('Parent item')
})

const paths = (filter: string, s = source()) => buildPickList(s, filter).items.map((i) => i.path)

describe('paths', () => {
	it('shows the source selector only for complete input and result references', () => {
		expect(directInputSource(" flow_input['order id'] ")).toBe('Flow input › order id')
		for (const expr of [
			'results.a?',
			'results.a.',
			'flow_input.lines[',
			'flow_input.lines[i]',
			'results.a.total()'
		]) {
			expect(directInputSource(expr)).toBeUndefined()
		}
	})

	it('replaces a direct source even with the caret at the start, preserving surrounding calculations', () => {
		const path = 'results.a.gross'
		expect(tokenAround(path, 0)).toMatchObject({ start: 0, end: path.length })
		expect(directInputSource('results.a?.items[0]["unit price"]', source().summaries)).toBe(
			'Fetch customer › items › [0] › unit price'
		)
		const calculation = path + ' - flow_input.fee'
		expect(directInputSource(calculation)).toBeUndefined()
		expect(tokenAround(calculation, path.length)).toMatchObject({ start: 0, end: path.length })
	})

	it('uses bracket notation for keys that are not identifiers, and indices for arrays', () => {
		expect(paths('results.a.')).toEqual([
			'results.a.customer',
			'results.a["first name"]',
			'results.a["x-id"]',
			'results.a["1abc"]',
			'results.a.payload',
			'results.a.tags',
			'results.a.items'
		])
		expect(paths('results.a.items[')).toEqual(['results.a.items[0]', 'results.a.items[1]'])
		expect(paths('results.a["first name"]')).toEqual(['results.a["first name"]'])
	})

	it('reads a step that may not have run through ?.', () => {
		const s = source({ optionalIds: ['a'] })
		expect(paths('results.a.cust', s)).toEqual(['results.a?.customer'])
		expect(buildPickList(s, 'results.a?.customer.').items[0]).toMatchObject({
			path: 'results.a?.customer.address',
			drill: 'results.a?.customer.address.'
		})
	})
})

describe('drill-down', () => {
	it('lists the children of the value typed, filtered by the partial key', () => {
		const list = buildPickList(source(), 'results.a.customer.address.ci')
		expect(list.items.map((i) => [i.path, i.preview])).toEqual([
			['results.a.customer.address.city', '"Lyon"']
		])
		expect(list.browsing).toMatchObject({
			path: 'results.a.customer.address',
			size: '2 keys',
			up: 'results.a.customer.',
			atSeparator: false
		})
	})

	it('opens objects and non-empty arrays only', () => {
		const byPath = Object.fromEntries(
			buildPickList(source(), 'results.a.').items.map((i) => [i.path, i.drill])
		)
		expect(byPath['results.a.customer']).toBe('results.a.customer.')
		expect(byPath['results.a.items']).toBe('results.a.items[')
		expect(byPath['results.a.tags']).toBeUndefined()
		expect(byPath['results.a["1abc"]']).toBeUndefined()
		expect(byPath['results.a.payload']).toBeUndefined()
	})

	it('goes up to the whole list from a step result', () => {
		expect(buildPickList(source(), 'results.loop[').browsing).toMatchObject({
			up: '',
			atSeparator: true
		})
		expect(buildPickList(source(), 'results.loop[0].').browsing?.up).toBe('results.loop[')
	})

	it('opens a node of the graph at what it holds, or at its own row while that is unknown', () => {
		expect(browseToken(source(), 'flow_input')).toBe('flow_input.')
		expect(browseToken(source(), 'results.a')).toBe('results.a.')
		expect(browseToken(source(), 'results.list')).toBe('results.list[')
		expect(browseToken(source({ optionalIds: ['a'] }), 'results.a')).toBe('results.a?.')
		expect(browseToken(source(), 'results.untested')).toBe('results.untested')
	})
})

describe('caps', () => {
	it('lists the first indices of a long array and reaches others by index', () => {
		const list = buildPickList(source(), 'results.list[')
		expect(list.items).toHaveLength(20)
		expect(list.note).toMatch(/2,000/)
		expect(paths('results.list[1500')[0]).toBe('results.list[1500]')
	})

	it('caps the keys of a large object and says so', () => {
		const list = buildPickList(source(), 'results.big.')
		expect(list.items).toHaveLength(100)
		expect(list.note).toMatch(/300 keys/)
		expect(paths('results.big.k299')).toEqual(['results.big.k299'])
	})
})

describe('bare words', () => {
	it('find nested values by their key, an array through its first item', () => {
		expect(paths('city')).toEqual([
			'flow_input.customer.address.city',
			'results.a.customer.address.city'
		])
		expect(paths('sku')).toContain('results.a.items[0].sku')
	})
})

describe('adding a flow input', () => {
	const asking = (flow_input: Record<string, unknown> | undefined) =>
		source({
			newFlowInput: 'amount',
			pickableProperties: flow_input && { ...source().pickableProperties!, flow_input }
		})
	const offered = (filter: string, s = asking({})) =>
		buildPickList(s, filter).items.some((i) => i.addsFlowInput === 'amount')

	it('is offered after the flow inputs, while none has its name', () => {
		expect(buildPickList(asking({}), '').items[0]).toMatchObject({
			path: 'flow_input.amount',
			group: 'Flow input'
		})
		expect(paths('', asking({ n: 1 })).slice(0, 2)).toEqual(['flow_input.n', 'flow_input.amount'])
		expect(offered('', asking({ amount: 3 }))).toBe(false)
		expect(offered('', asking(undefined))).toBe(false)
	})

	it('is filtered like the flow inputs', () => {
		expect(offered('amo')).toBe(true)
		expect(offered('42')).toBe(false)
		expect(offered('flow_input.')).toBe(true)
		expect(offered('flow_input.am')).toBe(true)
		expect(offered('flow_input.x')).toBe(false)
		expect(offered('results.a.')).toBe(false)
	})
})

it("lists a setting's own result first, under its group, and opens it like a step result", () => {
	const s = source({
		stepResult: { group: 'This step', values: { result: { duplicate: true, id: 3 } } }
	})
	expect(buildPickList(s, '').items.slice(0, 3)).toMatchObject([
		{ path: 'result', group: 'This step', drill: 'result.' },
		{ path: 'result.duplicate', group: 'This step', preview: 'true' },
		{ path: 'result.id', group: 'This step' }
	])
	expect(paths('result.dup', s)).toEqual(['result.duplicate'])
})

describe('tokenAround', () => {
	it('takes a quoted key with spaces and the closing an editor added', () => {
		const text = 'x + results.a["first na"]'
		expect(tokenAround(text, text.length - 2)).toEqual({
			start: 4,
			end: text.length,
			token: 'results.a["first na'
		})
		const t2 = 'results.list[]'
		expect(tokenAround(t2, t2.length - 1)).toMatchObject({ end: t2.length, token: 'results.list[' })
	})
})

describe('variables and resources', () => {
	it('are listed by folder until something is typed, which searches them all', () => {
		const s = source({
			variables: { 'u/admin/key': '***' },
			resources: {
				'f/support/tickets/triage': 'Triage assistant',
				'f/support/reply': '',
				'u/admin/db': 'Main database'
			}
		})
		const top = buildPickList(s, '').items.filter((i) => i.group === 'Resources')
		expect(top.map((i) => i.folder?.path)).toEqual(['u/admin', 'f/support'])
		expect(top[1].folder?.size).toBe('2 resources')

		const folder = { kind: 'resource', path: 'f/support' } as const
		const inside = buildPickList(s, '', folder)
		expect(inside.items.map((i) => i.folder?.name ?? i.path)).toEqual([
			'tickets',
			"resource('f/support/reply')"
		])
		expect(inside.browsing).toMatchObject({ path: 'f/support', size: '2 resources' })
		expect(parentFolder({ kind: 'resource', path: 'f/support/tickets' })).toEqual(folder)
		expect(parentFolder(folder)).toBeUndefined()

		expect(buildPickList(s, 'triage', folder).items.map((i) => i.path)).toEqual([
			"resource('f/support/tickets/triage')"
		])
	})
})

describe('previewValue', () => {
	it('stays one readable line', () => {
		expect(previewValue({ city: 'x', zip: 1 })).toBe('{ city, zip }')
		expect(previewValue(big)).toMatch(/^\{ k0, k1, .*… 300 keys \}$/)
		expect(previewValue([1, 2, 3])).toBe('[3 items]')
		expect(previewValue('a\nb')).toBe('"a b"')
	})
})
