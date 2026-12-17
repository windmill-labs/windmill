import { expect, it, vi } from 'vitest'
import { projectRoot } from './typescriptProjects'

vi.unmock('@codingame/monaco-vscode-standalone-typescript-language-features/worker')

it('keeps Bun declarations out of native editors even when they arrive after both models', async () => {
	vi.stubGlobal('self', {})
	try {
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
	} finally {
		vi.unstubAllGlobals()
	}
})
