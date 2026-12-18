import { describe, expect, it } from 'vitest'
import {
	planAppComponentRename,
	renameAppComponent,
	renameIdInCode,
	renameIdInTemplate
} from './appRename'
import type { App } from '../types'

const AN = new Map([['a', 'n']])

function item(id: string, data: Record<string, any>) {
	return { id, data: { id, ...data } }
}

function makeApp(): App {
	return {
		grid: [
			item('a', { type: 'textinputcomponent', configuration: {} }),
			item('b', {
				type: 'textcomponent',
				configuration: {},
				componentInput: {
					type: 'templatev2',
					fieldType: 'template',
					eval: 'Mail a.b@x.com: ${a.result}',
					connections: [{ componentId: 'a', id: 'result' }]
				}
			}),
			item('c', {
				type: 'buttoncomponent',
				onChange: ['a', 'b'],
				configuration: {
					label: { type: 'evalv2', expr: '{ k: data.a.x, "m": a?.result }', connections: [] },
					placeholder: { type: 'static', value: 'a.result' }
				},
				componentInput: {
					type: 'runnable',
					// Runnable argument names are arbitrary, even ones like `schema`.
					fields: {
						schema: { type: 'connected', connection: { componentId: 'a', path: 'result' } }
					},
					runnable: {
						type: 'runnableByName',
						name: 'r',
						inlineScript: {
							language: 'frontend',
							content: "const x = 1\nsetValue('a', a.result)\nreturn ab.result",
							refreshOn: [{ id: 'a', key: 'result' }]
						}
					}
				}
			})
		],
		hiddenInlineScripts: [],
		fullscreen: false,
		unusedInlineScripts: [],
		norefresh: false
	} as unknown as App
}

describe('app component rename', () => {
	it('rewrites identifier references only', () => {
		expect(
			renameIdInCode(
				"a.x + a?.y + a['z'] + ba.x + o.a.x + o?.a.x + [...a.x] + setValue('a', 1) + askNewResource('a')",
				AN
			)
		).toBe(
			"n.x + n?.y + n['z'] + ba.x + o.a.x + o?.a.x + [...n.x] + setValue('n', 1) + askNewResource('n')"
		)
	})

	it('keeps strings, comments and regex literals as written', () => {
		const code =
			"a.x.replaceAll('a.', '') + fetch(\"https://a.b.com\") // a.x\n" +
			'/* a.x */ a.x.match(/a.b/) + `a.x ${a.y + `${a.z}`}` + setValue(`a`) + 6 / a.x / 2\n' +
			'data. a.x; if (f) /a.b/.test(t); (b) / a\n  .x; if (s.endsWith(")")) /a.b/.exec(s)\n' +
			'await /a.b/.test(t)'
		expect(renameIdInCode(code, AN)).toBe(
			"n.x.replaceAll('a.', '') + fetch(\"https://a.b.com\") // a.x\n" +
				'/* a.x */ n.x.match(/a.b/) + `a.x ${n.y + `${n.z}`}` + setValue(`n`) + 6 / n.x / 2\n' +
				'data. a.x; if (f) /a.b/.test(t); (b) / n\n  .x; if (s.endsWith(")")) /a.b/.exec(s)\n' +
				'await /a.b/.test(t)'
		)
	})

	it('rewrites template placeholders only, including ones holding braces', () => {
		expect(renameIdInTemplate('a.b@x.com ${ {k: 1}.k + a.x } \\${a.y}', AN)).toBe(
			'a.b@x.com ${ {k: 1}.k + n.x } \\${a.y}'
		)
		// Raw backticks are literal text, as the runtime escapes them before evaluating.
		expect(renameIdInTemplate("Use `a.x` if you're ready: ${a.y}", AN)).toBe(
			"Use `a.x` if you're ready: ${n.y}"
		)
	})

	it('renames subcomponents, their subgrids and the references to them', () => {
		const app = {
			grid: [
				item('t', {
					type: 'tablecomponent',
					configuration: {},
					actionButtons: [{ id: 't_0', type: 'buttoncomponent', configuration: {} }]
				}),
				item('x', {
					type: 'textcomponent',
					configuration: {},
					componentInput: {
						type: 'evalv2',
						expr: 't_0.loading || t.result',
						connections: [{ componentId: 't_0', id: 'loading' }]
					}
				})
			],
			subgrids: { 't-0': [], 't_0-0': [] },
			hiddenInlineScripts: []
		} as unknown as App
		renameAppComponent(app, 't', 'u')
		const [t, x] = app.grid.map((g) => g.data as any)
		expect(t.actionButtons[0].id).toBe('u_0')
		expect(x.componentInput.expr).toBe('u_0.loading || u.result')
		expect(x.componentInput.connections).toEqual([{ componentId: 'u_0', id: 'loading' }])
		expect(Object.keys(app.subgrids ?? {})).toEqual(['u-0', 'u_0-0'])
	})

	it('plans without mutating, then applies the same changes', () => {
		const app = makeApp()
		const before = JSON.stringify(app)
		const changes = planAppComponentRename(app, 'a', 'n')
		expect(JSON.stringify(app)).toBe(before)
		expect(changes.map((c) => `${c.componentId} ${c.where}: ${c.after}`)).toEqual([
			'b Data source: Mail a.b@x.com: ${n.result}',
			'c onChange: n',
			'c label: { k: data.a.x, "m": n?.result }',
			'c schema: n.result',
			"c Frontend script: setValue('n', n.result)",
			'c refreshOn: n.result'
		])

		renameAppComponent(app, 'a', 'n')
		const [a, b, c] = app.grid.map((x) => x.data as any)
		expect(a.id).toBe('n')
		expect(b.componentInput.connections).toEqual([{ componentId: 'n', id: 'result' }])
		expect(c.onChange).toEqual(['n', 'b'])
		expect(c.configuration.placeholder.value).toBe('a.result')
		expect(c.componentInput.runnable.inlineScript.refreshOn).toEqual([{ id: 'n', key: 'result' }])
		expect(c.componentInput.runnable.inlineScript.content).toContain('return ab.result')
	})

	it('renames IDs spelled with escapes', () => {
		const app = {
			grid: [
				item('z', { type: 'modalcomponent', configuration: {} }),
				item('x', {
					type: 'textcomponent',
					configuration: {},
					componentInput: { type: 'evalv2', expr: "open('\\x7a')" }
				}),
				item('y', {
					type: 'textcomponent',
					configuration: {},
					componentInput: { type: 'evalv2', expr: "\\u007a.open || open('\\u007a\\\n')" }
				})
			],
			subgrids: {},
			hiddenInlineScripts: []
		} as unknown as App
		expect(planAppComponentRename(app, 'z', 'n').map((c) => c.after)).toEqual([
			"open('n')",
			"n.open || open('n')"
		])
	})
})
