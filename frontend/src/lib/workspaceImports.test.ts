import { describe, expect, it } from 'vitest'
import { flowUsesWorkspaceScripts, importsWorkspaceScripts } from './workspaceImports'

describe('importsWorkspaceScripts', () => {
	it('sees Python relative and workspace imports, not packages', async () => {
		expect(await importsWorkspaceScripts('python3', 'from .helper import a')).toBe(true)
		expect(await importsWorkspaceScripts('python3', 'from f.lib.helper import a')).toBe(true)
		expect(await importsWorkspaceScripts('python3', 'import f.lib.helper as h')).toBe(true)
		expect(await importsWorkspaceScripts('python3', 'import wmill\nfrom requests import get')).toBe(
			false
		)
	})
})

describe('flowUsesWorkspaceScripts', () => {
	it('sees script steps at any depth and inline imports, not hub steps', async () => {
		const loop = (modules: unknown[]) => ({
			modules: [{ value: { type: 'forloopflow', modules } }]
		})
		expect(
			await flowUsesWorkspaceScripts(loop([{ value: { type: 'script', path: 'f/x/a' } }]))
		).toBe(true)
		expect(
			await flowUsesWorkspaceScripts(loop([{ value: { type: 'script', path: 'hub/1/x' } }]))
		).toBe(false)
		const inline = (content: string) => ({
			modules: [{ value: { type: 'rawscript', language: 'python3', content } }]
		})
		expect(await flowUsesWorkspaceScripts(inline('from .helper import a'))).toBe(true)
		expect(await flowUsesWorkspaceScripts(inline('def main(): pass'))).toBe(false)
	})
})
