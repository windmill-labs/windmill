import { describe, expect, it } from 'vitest'
import {
	buildLintSource,
	diagnosticsToLintResult,
	packageTypeGaps,
	type WorkerDiagnostic
} from './lintCode'

const code = [
	"import { foo } from './sibling'",
	"import * as wmill from 'windmill-client'",
	'export async function main(db: RT.Postgresql) {',
	'  const x: number = "a"',
	'}'
].join('\n')

function at(text: string, rest: Omit<WorkerDiagnostic, 'start'>): WorkerDiagnostic {
	return { start: code.indexOf(text), ...rest }
}

describe('buildLintSource', () => {
	it('keeps the code first and the resource types local to the module', () => {
		const source = buildLintSource(code, 'namespace RT {\n  type Postgresql = {}\n}')
		expect(source.startsWith(code + '\n')).toBe(true)
		// Without `export {}` a file with no import or export is a script, and its RT is global;
		// without `declare` the namespace's types are not exported.
		expect(source.slice(code.length)).toBe(
			'\nexport {}\ndeclare namespace RT {\n  type Postgresql = {}\n}\n'
		)
	})
})

describe('diagnosticsToLintResult', () => {
	it('reports errors and warnings at their line and column, and drops the rest', () => {
		const result = diagnosticsToLintResult(
			[
				at('x: number', {
					category: 1,
					code: 2322,
					messageText: "Type 'string' is not assignable"
				}),
				at('wmill', { category: 0, code: 6133, messageText: 'unused' }),
				// A suggestion is a hint in the editor, which the lint does not report.
				at('main', { category: 2, code: 80006, messageText: 'suggestion' }),
				at('db', { category: 1, code: 7006, messageText: 'ignored by the editor' })
			],
			code,
			[7006]
		)
		expect(result.errors).toEqual([
			{ startLineNumber: 4, startColumn: 9, message: "Type 'string' is not assignable" }
		])
		expect(result.warnings).toEqual([{ startLineNumber: 2, startColumn: 13, message: 'unused' }])
		expect([result.errorCount, result.warningCount]).toEqual([1, 1])
	})

	it('drops what lies in the appended declarations', () => {
		const result = diagnosticsToLintResult(
			[{ start: code.length + 1, category: 1, code: 2304, messageText: 'x' }],
			code,
			[]
		)
		expect(result.errorCount).toBe(0)
	})

	it('keeps an error at the end of the code, where an unterminated string or block is reported', () => {
		const result = diagnosticsToLintResult(
			[{ start: code.length, category: 1, code: 1005, messageText: "'}' expected." }],
			code,
			[]
		)
		expect(result.errors).toEqual([
			{ startLineNumber: 5, startColumn: 2, message: "'}' expected." }
		])
	})

	it('drops a missing-module error only for an import it deliberately skipped', () => {
		const missing = (spec: string) =>
			at(`'${spec}'`, {
				category: 1,
				code: 2307,
				messageText: `Cannot find module '${spec}' or its corresponding type declarations.`
			})
		const result = diagnosticsToLintResult(
			[missing('./sibling'), missing('windmill-client')],
			code,
			[],
			['./sibling']
		)
		expect(result.errors.map((e) => e.startLineNumber)).toEqual([2])
	})

	it('flattens a message chain', () => {
		const result = diagnosticsToLintResult(
			[
				at('x: number', {
					category: 1,
					code: 2322,
					messageText: { messageText: 'outer', next: [{ messageText: 'inner' }] }
				})
			],
			code,
			[]
		)
		expect(result.errors[0].message).toBe('outer\n  inner')
	})
})

describe('packageTypeGaps', () => {
	const libs = [
		'file:///node_modules/lodash/index.d.ts',
		'file:///node_modules/@types/node/fs.d.ts',
		'file:///node_modules/@types/scope__pkg/index.d.ts',
		'file:///node_modules/lodahs/package.json',
		'file:///node_modules/zod@3/index.d.ts'
	]

	it('names the packages with no declarations of their own or from DefinitelyTyped', () => {
		expect(
			packageTypeGaps(
				['lodash', 'node', '@scope/pkg', 'zod@3', 'bun:sqlite', 'lodahs', 'lodash'],
				libs,
				new Set()
			)
		).toEqual({ untyped: ['lodahs'], incomplete: [] })
	})

	it('names a package one of whose declaration files did not download', () => {
		expect(
			packageTypeGaps(
				['lodash', 'zod@3', '@scope/pkg'],
				libs,
				new Set(['lodash', '@types/scope__pkg'])
			)
		).toEqual({ untyped: [], incomplete: ['lodash', '@scope/pkg'] })
	})
})
