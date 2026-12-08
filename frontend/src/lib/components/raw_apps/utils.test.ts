import { describe, expect, it, vi } from 'vitest'

import {
	canonicalRawAppDiffValue,
	createRawAppBuildTracker,
	formatBuildFailureForChat,
	formatRuntimeLogsForChat,
	genWmillTs,
	normalizeRawAppRuntimeLogs,
	rawAppCtx,
	rawAppPreviewModules,
	stripRawAppDiffNoise,
	uiBuilderFiles,
	filesFromUiBuilder,
	type EditorConfigMemory,
	type Runnable
} from './utils'

describe('rawAppPreviewModules', () => {
	const inline = (language: 'bun' | 'python3', content: string) =>
		({ type: 'inline', inlineScript: { language, content } }) as unknown as Runnable

	it('ships only the same-language runnables reached through imports', () => {
		const runnables = {
			get: inline('bun', "import { a } from './a'\nimport { p } from './py'"),
			a: inline('bun', 'import { b } from "./b.ts"'),
			b: inline('bun', "import { g } from './get'\nexport const b = 1"),
			unused: inline('bun', 'export const u = 1'),
			main: inline('bun', 'export const m = 1'),
			py: inline('python3', 'from .helpers import x')
		}
		// `get` itself ships too once the cycle through `b` reaches it, as deploy does.
		expect(Object.keys(rawAppPreviewModules(runnables, 'get') ?? {}).sort()).toEqual([
			'a.ts',
			'b.ts',
			'get.ts'
		])
		expect(rawAppPreviewModules(runnables, 'unused')).toBeUndefined()
		expect(
			rawAppPreviewModules({ ...runnables, helpers: inline('python3', 'x = 1') }, 'py')
		).toEqual({ 'helpers.py': { language: 'python3', content: 'x = 1' } })
	})
})

const flowSchema = {
	$schema: 'https://json-schema.org/draft/2020-12/schema',
	type: 'object',
	required: ['string_input'],
	properties: {
		string_input: {
			type: 'string',
			default: ''
		},
		count: {
			type: 'integer'
		}
	}
} as const

describe('rawAppCtx', () => {
	it("carries the page's query without Windmill's own parameters", () => {
		expect(rawAppCtx(undefined, 'ws', 'u/me/app', '?customer=42&wm_coep=1&tab=b').query).toEqual({
			customer: '42',
			tab: 'b'
		})
		expect(rawAppCtx(undefined, 'ws', 'u/me/app', '').query).toEqual({})
	})
})

describe('genWmillTs', () => {
	it('generates the correct flow args type for path runnables', () => {
		const runnables: Record<string, Runnable> = {
			myflow: {
				type: 'path',
				runType: 'flow',
				path: 'u/dev/my_flow',
				name: 'My flow',
				schema: flowSchema,
				fields: {
					count: {
						type: 'static',
						value: 1,
						fieldType: 'number'
					}
				}
			}
		}

		const dts = genWmillTs(runnables)

		expect(dts).toContain(
			'myflow: (args: { string_input: string }, opts?: { memoryId?: string }) => Promise<any>;'
		)
	})

	it('leaves ctx fields out of the args type, the server fills them', () => {
		const runnables: Record<string, Runnable> = {
			myflow: {
				type: 'path',
				runType: 'flow',
				path: 'u/dev/my_flow',
				name: 'My flow',
				schema: flowSchema,
				fields: {
					string_input: { type: 'ctx', ctx: 'username', fieldType: 'text' }
				}
			}
		}

		expect(genWmillTs(runnables)).toContain(
			'myflow: (args: { count?: number }, opts?: { memoryId?: string }) => Promise<any>;'
		)
	})

	it('quotes flow input names that are not valid identifiers', () => {
		const runnables: Record<string, Runnable> = {
			myflow: {
				type: 'path',
				runType: 'flow',
				path: 'u/dev/my_flow',
				name: 'My flow',
				schema: {
					type: 'object',
					required: ['user-name'],
					properties: { 'user-name': { type: 'string' } }
				},
				fields: {}
			}
		}

		// `user-name: string` is unparseable, so the whole generated d.ts is
		// rejected and every backend call in the editor loses its types.
		expect(genWmillTs(runnables)).toContain('myflow: (args: { "user-name": string }, ')
	})
})

describe('normalizeRawAppRuntimeLogs', () => {
	it('keeps only well-formed runtime log entries', () => {
		const entries = normalizeRawAppRuntimeLogs([
			{ level: 'log', message: 'ready', ts: 1718000000000 },
			{ level: 'trace', message: 'unsupported level', ts: 1718000000000 },
			{ level: 'error', message: 'bad date', ts: Number.MAX_VALUE },
			{ level: 'warn', message: 123, ts: 1718000000000 },
			'not an entry'
		])

		expect(entries).toEqual([{ level: 'log', message: 'ready', ts: 1718000000000 }])
		expect(formatRuntimeLogsForChat(entries)).toBe('[06:13:20.000] LOG: ready')
	})
})

describe('formatBuildFailureForChat', () => {
	it('reports the build error with the bundler log tail, without install noise', () => {
		const logs = [
			'Installing react …',
			'Using cached resolution for react@19.0.0: 19.0.0',
			'Resolved react@19.0.0',
			'Using idb cache for react@19.0.0 …',
			'[esbuild] Build started...',
			'[esbuild] Build failed: Build failed with 1 error:',
			'App.tsx:1:15: ERROR: Unexpected ";"'
		].join('\n')
		const report = formatBuildFailureForChat('App.tsx:1:15: ERROR: Unexpected ";"', logs)

		expect(report).toContain('Build error:\nApp.tsx:1:15: ERROR: Unexpected ";"')
		expect(report).toContain('[esbuild] Build failed')
		expect(report).toContain('Installing react')
		expect(report).not.toContain('Using cached resolution')
		expect(report).not.toContain('Resolved react')
	})
})

describe('createRawAppBuildTracker', () => {
	it('keeps a timed-out build pending until it settles', async () => {
		vi.useFakeTimers()
		try {
			const tracker = createRawAppBuildTracker(1000)
			tracker.start()
			const first = tracker.wait()
			await vi.advanceTimersByTimeAsync(1000)
			await first
			expect(tracker.pending).toBe(true)

			let secondDone = false
			void tracker.wait().then(() => (secondDone = true))
			tracker.settle()
			await vi.advanceTimersByTimeAsync(0)
			expect(secondDone).toBe(true)
			expect(tracker.pending).toBe(false)
		} finally {
			vi.useRealTimers()
		}
	})

	it('ignores a settle for a generation an edit has superseded', () => {
		const tracker = createRawAppBuildTracker(1000)
		const gen = tracker.start()
		tracker.start()
		tracker.settle(gen)
		expect(tracker.pending).toBe(true)
	})
})

// A deployed raw-app row as returned by getAppByPath: nested `value`, plus the
// server-managed columns and a recomputed inline-script lock.
function deployedRow() {
	return {
		id: 42,
		raw_app: true,
		is_draft: false,
		created_at: '2024-01-01',
		created_by: 'admin',
		versions: [1, 2],
		extra_perms: { 'u/admin': true },
		summary: 'app',
		path: 'u/admin/app',
		policy: { execution_mode: 'publisher' },
		value: {
			files: { '/App.tsx': 'export default 1' },
			runnables: {
				a: { type: 'inline', inlineScript: { content: 'main()', language: 'bun', lock: 'deps\n' } }
			}
		}
	}
}

describe('stripRawAppDiffNoise', () => {
	it('drops server-managed columns, nulls inline locks and canonicalizes data', () => {
		const cleaned = stripRawAppDiffNoise(deployedRow())

		for (const key of [
			'raw_app',
			'id',
			'created_at',
			'created_by',
			'versions',
			'extra_perms',
			'is_draft'
		]) {
			expect(cleaned).not.toHaveProperty(key)
		}
		expect(cleaned.value.runnables.a.inlineScript.lock).toBeUndefined()
		// absent `data` is canonicalized to the default empty shape
		expect(cleaned.value.data).toEqual({ tables: [], datatable: undefined, schema: undefined })
	})

	it('does not mutate the input (live editor state)', () => {
		const input = deployedRow()
		stripRawAppDiffNoise(input)
		expect(input.raw_app).toBe(true)
		expect(input.value.runnables.a.inlineScript.lock).toBe('deps\n')
	})

	it('handles the flat editor/draft shape (files/runnables top-level)', () => {
		const flat = {
			summary: 'app',
			files: { '/App.tsx': 'x' },
			runnables: {
				a: { type: 'inline', inlineScript: { content: 'm()', language: 'bun', lock: 'l' } }
			}
		}
		const cleaned = stripRawAppDiffNoise(flat)
		expect(cleaned.runnables.a.inlineScript.lock).toBeUndefined()
		expect(cleaned.data).toEqual({ tables: [], datatable: undefined, schema: undefined })
	})
})

describe('canonicalRawAppDiffValue', () => {
	it('collapses a nested deployed row and a flat draft to an identical value when content matches', () => {
		const deployed = deployedRow()
		// The flat draft shape a raw app autosaves: top-level files/runnables/data,
		// no server columns, lock cleared on edit.
		const draft = {
			summary: 'app',
			files: { '/App.tsx': 'export default 1' },
			runnables: { a: { type: 'inline', inlineScript: { content: 'main()', language: 'bun' } } },
			data: { tables: [] },
			policy: { execution_mode: 'publisher' }
		}

		expect(canonicalRawAppDiffValue(deployed)).toEqual(canonicalRawAppDiffValue(draft))
	})

	it('still surfaces a real change (summary edit)', () => {
		const deployed = deployedRow()
		const draft = {
			summary: 'app EDITED',
			files: { '/App.tsx': 'export default 1' },
			runnables: { a: { type: 'inline', inlineScript: { content: 'main()', language: 'bun' } } },
			data: { tables: [] }
		}

		const a = canonicalRawAppDiffValue(deployed)
		const b = canonicalRawAppDiffValue(draft)
		expect(a).not.toEqual(b)
		expect(a.summary).toBe('app')
		expect(b.summary).toBe('app EDITED')
	})
})

describe('uiBuilderFiles', () => {
	it('keeps app sources and drops directory entries and node_modules files', () => {
		expect(
			uiBuilderFiles({
				'/index.tsx': 'a',
				'/src/node_modules_helper.ts': 'b',
				'/src/': '',
				'/node_modules/tailwindcss/dist/lib.mjs': 'x',
				'node_modules/pkg/index.js': 'x',
				'./node_modules/pkg/index.js': 'x',
				'/src/vendor/node_modules/pkg/index.js': 'x',
				'\\node_modules\\pkg\\index.js': 'x'
			})
		).toEqual({ '/index.tsx': 'a', '/src/node_modules_helper.ts': 'b' })
	})
})

describe('uiBuilderFiles editor configs', () => {
	const nested = `{
	// paths for the sub project
	"compilerOptions": {
		"jsx": "react-jsx",
		"plugins": [{ "name": "https://example.test/plugin" }],
		"paths": { "@/*": ["./*"] },
	},
}`

	it('removes compilerOptions.plugins, keeps the rest of the text and says so', () => {
		const notices: string[] = []
		const out = uiBuilderFiles(
			{ '/src/sub/tsconfig.json': nested },
			{ notice: (path, message) => notices.push(`${path}: ${message}`) }
		)['/src/sub/tsconfig.json']
		expect(out).not.toContain('plugins')
		expect(out).toContain('// paths for the sub project')
		expect(out).toContain('"jsx": "react-jsx"')
		expect(out).toContain('"paths": { "@/*": ["./*"] }')
		expect(notices).toEqual([
			expect.stringMatching(/^\/src\/sub\/tsconfig.json: compilerOptions.plugins/)
		])
	})

	it('removes plugins from any JSON a config can extend, and from repeated keys', () => {
		const out = uiBuilderFiles({
			'/src/base.json': '{"compilerOptions":{"plugins":[{"name":"a"}]}}',
			'/jsconfig.app.json':
				'{"compilerOptions":{"plugins":[]},"compilerOptions":{"plugins":[{"name":"b"}]}}'
		})
		expect(out['/src/base.json']).toBe('{"compilerOptions":{}}')
		expect(out['/jsconfig.app.json'] ?? '').not.toContain('plugins')
	})

	it('leaves every other config option and file byte for byte', () => {
		const files = {
			'/tsconfig.json': `{
	"extends": "./tsconfig.base.json",
	"compilerOptions": { "baseUrl": ".", "paths": { "@/*": ["src/*"] }, "jsx": "preserve", "types": ["vite/client"] },
	"include": ["src"],
	"references": [{ "path": "./tsconfig.node.json" }]
}`,
			'/tsconfig.base.json': '{ "compilerOptions": { "strict": true } }\n',
			'/package.json': '{"name":"app","plugins":["x"]}',
			'/.eslintrc.json': '{"plugins":["svelte"]}',
			'/data.json': '{ "not": valid',
			'/.vscodeignore': 'src',
			'/src/vscode/settings.ts': 'a',
			'/src/index.ts': 'export const plugins = { compilerOptions: 1 }'
		}
		expect(uiBuilderFiles(files)).toEqual(files)
	})

	it('keeps unparseable configs and .vscode files out, saying why', () => {
		const notices: string[] = []
		expect(
			uiBuilderFiles(
				{
					'/src/sub/tsconfig.json': '{ "compilerOptions": ',
					'/src/sub/jsconfig.json': '[]',
					'/.vscode/settings.json': '{}',
					'/src/.vscode/tasks.json': '{}',
					'/src/index.ts': 'a'
				},
				{ notice: (path) => notices.push(path) }
			)
		).toEqual({ '/src/index.ts': 'a' })
		expect(notices.sort()).toEqual([
			'/.vscode/settings.json',
			'/src/.vscode/tasks.json',
			'/src/sub/jsconfig.json',
			'/src/sub/tsconfig.json'
		])
	})

	it('opens an unparseable config in a builder that runs no TS server plugins', () => {
		const broken = '{ "compilerOptions": { "plugins": [{ "name": "p" }] '
		expect(uiBuilderFiles({ '/tsconfig.json': broken }, { unparsedConfigs: true })).toEqual({
			'/tsconfig.json': broken
		})
	})

	it('passes a file the editor already holds with the same text', () => {
		const typing = '{ "compilerOptions": '
		expect(
			uiBuilderFiles({ '/tsconfig.json': typing }, { held: { '/tsconfig.json': typing } })
		).toEqual({ '/tsconfig.json': typing })
	})
})

describe('filesFromUiBuilder', () => {
	it('keeps the stored text of files the editor did not change', () => {
		const stored = {
			'/src/sub/tsconfig.json': '{"compilerOptions":{"plugins":[{"name":"p"}],"strict":true}}',
			'/src/sub/.vscode/settings.json': '{}',
			'/src/index.ts': 'a'
		}
		const sent = uiBuilderFiles(stored)
		const received = { ...sent, '/src/index.ts': 'b', '/src/new.ts': 'c' }
		const merged = filesFromUiBuilder(received, sent, stored)
		expect(merged).toEqual({ ...stored, '/src/index.ts': 'b', '/src/new.ts': 'c' })
		expect(uiBuilderFiles(merged, { held: received })).toEqual(received)
	})

	it('puts the plugins back into a config edited in the editor, and sends the edit back unchanged', () => {
		const stored = {
			'/tsconfig.json':
				'{\n  "compilerOptions": {\n    "plugins": [{ "name": "next" }],\n    "strict": true\n  }\n}'
		}
		const configs: EditorConfigMemory = {}
		const sent = uiBuilderFiles(stored, { configs })
		expect(sent['/tsconfig.json']).toBe('{\n  "compilerOptions": {\n    "strict": true\n  }\n}')
		const edited = sent['/tsconfig.json'].replace('"strict": true', '"strict": false')
		const merged = filesFromUiBuilder({ '/tsconfig.json': edited }, sent, stored, configs)
		expect(merged['/tsconfig.json']).toBe(
			'{\n  "compilerOptions": {\n    "strict": false,\n    "plugins": [{ "name": "next" }]\n  }\n}'
		)
		expect(uiBuilderFiles(merged, { configs })).toEqual({ '/tsconfig.json': edited })
	})

	it('takes the editor version of a config that no longer parses and drops deleted files', () => {
		const stored = { '/tsconfig.json': '{"compilerOptions":{"plugins":[]}}', '/a.ts': 'a' }
		const configs: EditorConfigMemory = {}
		const sent = uiBuilderFiles(stored, { configs })
		expect(filesFromUiBuilder({ '/tsconfig.json': '{ ' }, sent, stored, configs)).toEqual({
			'/tsconfig.json': '{ '
		})
	})
})
