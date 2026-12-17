import { describe, expect, it } from 'vitest'
import { planAppComponentRename, renameAppComponent, renameIdInCode } from './appRename'
import type { App } from '../types'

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
					label: { type: 'evalv2', expr: 'data.a.x + a?.result', connections: [] },
					placeholder: { type: 'static', value: 'a.result' }
				},
				componentInput: {
					type: 'runnable',
					fields: { x: { type: 'connected', connection: { componentId: 'a', path: 'result' } } },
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
		expect(renameIdInCode("a.x + a?.y + a['z'] + ba.x + o.a.x + setValue('a', 1)", 'a', 'n')).toBe(
			"n.x + n?.y + n['z'] + ba.x + o.a.x + setValue('n', 1)"
		)
	})

	it('plans without mutating, then applies the same changes', () => {
		const app = makeApp()
		const before = JSON.stringify(app)
		const changes = planAppComponentRename(app, 'a', 'n')
		expect(JSON.stringify(app)).toBe(before)
		expect(changes.map((c) => `${c.componentId} ${c.where}: ${c.after}`)).toEqual([
			'b Data source: Mail a.b@x.com: ${n.result}',
			'c onChange: n',
			'c label: data.a.x + n?.result',
			'c x: n.result',
			"c Frontend script: setValue('n', n.result)"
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
})
