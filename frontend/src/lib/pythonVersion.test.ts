import { describe, expect, it } from 'vitest'
import { resolveScriptPythonVersion } from './pythonVersion'

const body = 'def main():\n    return t"x"\n'

describe('resolveScriptPythonVersion', () => {
	it('falls back to the instance version, then the worker default', () => {
		expect(resolveScriptPythonVersion(body, '3.14')).toBe('3.14')
		expect(resolveScriptPythonVersion(body, '3.13.2')).toBe('3.13')
		expect(resolveScriptPythonVersion(body, 'default')).toBe('3.12')
		expect(resolveScriptPythonVersion(body, null)).toBe('3.12')
		expect(resolveScriptPythonVersion(body, undefined)).toBeUndefined()
	})

	it('follows a per-script annotation over the instance version', () => {
		expect(resolveScriptPythonVersion('# py314\n' + body, '3.12')).toBe('3.14')
		expect(resolveScriptPythonVersion('# py314\n' + body, undefined)).toBe('3.14')
		expect(resolveScriptPythonVersion('import os\n# py314\n' + body, '3.12')).toBe('3.12')
	})

	it('picks the instance version when allowed, else the nearest newer, else the newest', () => {
		expect(resolveScriptPythonVersion('# py: >=3.11\n' + body, '3.13')).toBe('3.13')
		expect(resolveScriptPythonVersion('# py: >=3.14\n' + body, '3.12')).toBe('3.14')
		expect(resolveScriptPythonVersion('# py: <3.12\n' + body, '3.13')).toBe('3.11')
		expect(resolveScriptPythonVersion('# py: >=3.11\n# py_select_latest\n' + body, '3.12')).toBe(
			'3.15'
		)
		const pep723 = '# /// script\n# requires-python = ">=3.14"\n# dependencies = []\n# ///\n'
		expect(resolveScriptPythonVersion(pep723 + body, '3.13')).toBe('3.14')
	})

	it('reads compatible-release and excluded-series specifiers', () => {
		expect(resolveScriptPythonVersion('# py: ~=3.13.0\n' + body, '3.12')).toBe('3.13')
		expect(resolveScriptPythonVersion('# py: ~=3.13\n' + body, '3.12')).toBe('3.13')
		expect(resolveScriptPythonVersion('# py: !=3.12.*\n' + body, '3.12')).toBe('3.13')
		expect(resolveScriptPythonVersion('# py: >=3.12, !=3.13.*\n' + body, '3.13')).toBe('3.14')
	})
})
