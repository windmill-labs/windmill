import { describe, expect, it } from 'vitest'
import { flowUsesWorkspaceScripts, importsWorkspaceScripts } from './workspaceImports'

describe('importsWorkspaceScripts', () => {
	it('sees relative and path imports, not packages', () => {
		expect(importsWorkspaceScripts('bun', 'import { a } from "./helper"')).toBe(true)
		expect(importsWorkspaceScripts('deno', "import a from '/f/lib/a.ts'")).toBe(true)
		expect(importsWorkspaceScripts('bun', 'const m = await import("../x")')).toBe(true)
		expect(importsWorkspaceScripts('bun', 'import * as wmill from "windmill-client"')).toBe(false)
		expect(importsWorkspaceScripts('python3', 'from .helper import a')).toBe(true)
		expect(importsWorkspaceScripts('python3', 'from f.lib.helper import a')).toBe(true)
		expect(importsWorkspaceScripts('python3', 'import wmill\nfrom requests import get')).toBe(false)
	})
})

describe('flowUsesWorkspaceScripts', () => {
	it('sees script steps at any depth and inline imports, not hub steps', () => {
		const loop = (modules: unknown[]) => ({
			modules: [{ value: { type: 'forloopflow', modules } }]
		})
		expect(flowUsesWorkspaceScripts(loop([{ value: { type: 'script', path: 'f/x/a' } }]))).toBe(
			true
		)
		expect(flowUsesWorkspaceScripts(loop([{ value: { type: 'script', path: 'hub/1/x' } }]))).toBe(
			false
		)
		const inline = (content: string) => ({
			modules: [{ value: { type: 'rawscript', language: 'bun', content } }]
		})
		expect(flowUsesWorkspaceScripts(inline('import { a } from "/f/x/a"'))).toBe(true)
		expect(flowUsesWorkspaceScripts(inline('export function main() {}'))).toBe(false)
	})
})
