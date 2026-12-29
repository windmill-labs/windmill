import { afterEach, beforeEach, expect, it, vi } from 'vitest'
import { projectRoot, workspaceSdkPath } from './typescriptProjects'

vi.unmock('@codingame/monaco-vscode-standalone-typescript-language-features/worker')

beforeEach(() => {
	vi.stubGlobal('self', {})
})
afterEach(() => {
	vi.unstubAllGlobals()
})

it('keeps Bun declarations out of native editors even when they arrive after both models', async () => {
	const { create } = await import('./sqlTypePlugin.worker.js')
	const models = ['bun', 'bunnative', 'nativets'].map((lang) => ({
		uri: `${projectRoot(lang)}/main.ts`,
		version: 1,
		getValue: () => 'export const start = Bun.nanoseconds()'
	}))
	const worker = create({ getMirrorModels: () => models }, { compilerOptions: { noLib: true } })
	const check = () => Promise.all(models.map((m) => worker.getSemanticDiagnostics(m.uri)))
	const missing = [expect.objectContaining({ messageText: expect.stringContaining('Bun') })]
	expect(await check()).toEqual([missing, missing, missing])
	await worker.updateExtraLibs({
		'file:///node_modules/bun-types/index.d.ts': {
			version: 1,
			content: 'declare const Bun: { nanoseconds(): number }'
		}
	})
	expect(await check()).toEqual([[], missing, missing])
})

it('completes workspace names using the native SDK declarations', async () => {
	const { create } = await import('./sqlTypePlugin.worker.js')
	const uri = `${projectRoot('bunnative')}/main.ts`
	const code = 'import { datatable } from "windmill-client"; datatable("")'
	const worker = create(
		{ getMirrorModels: () => [{ uri, version: 1, getValue: () => code }] },
		{
			compilerOptions: { noLib: true, moduleResolution: 2 },
			extraLibs: {
				[`${projectRoot('bunnative')}/node_modules/windmill-client/index.d.ts`]: {
					version: 1,
					content: 'export function datatable(name: string): unknown'
				},
				[workspaceSdkPath('bunnative')]: {
					version: 1,
					content:
						'export {}; declare module "windmill-client" { export function datatable(name: "analytics"): unknown }'
				}
			}
		}
	)
	const completions = await worker.getCompletionsAtPosition(uri, code.lastIndexOf('"'), {})
	expect(completions?.entries ?? []).toContainEqual(expect.objectContaining({ name: 'analytics' }))
})
