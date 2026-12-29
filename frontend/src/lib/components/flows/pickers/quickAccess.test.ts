import { expect, it } from 'vitest'
import { quickAccess, quickPicks } from './quickAccess'

it('keeps all eligible shortcuts newest first for this user and workspace', () => {
	localStorage.clear()
	const menu = quickAccess('dev', 'alice')
	menu.rememberLanguage('go')
	menu.rememberLanguage('postgresql')
	menu.rememberIntegration('slack')
	menu.rememberIntegration('postgresql')
	menu.rememberLanguage('postgresql')

	const { recent } = quickAccess('dev', 'alice')
	const languages = ['go', 'postgresql']
	expect(quickPicks(languages, ['slack', 'postgresql'], recent)).toEqual([
		{ kind: 'language', id: 'postgresql' },
		{ kind: 'integration', id: 'postgresql' },
		{ kind: 'integration', id: 'slack' },
		{ kind: 'language', id: 'go' }
	])
	expect(quickPicks(languages, ['slack'], recent)).toEqual([
		{ kind: 'language', id: 'postgresql' },
		{ kind: 'integration', id: 'slack' },
		{ kind: 'language', id: 'go' }
	])
	expect(quickAccess('dev', 'bob').recent).toEqual([])
	expect(quickAccess('prod', 'alice').recent).toEqual([])
})

it('hides quick access until there are three distinct, eligible picks', () => {
	const slack = { kind: 'integration', id: 'slack' } as const
	const python = { kind: 'language', id: 'python3' } as const
	const apps = ['s3', 'slack', 'github']
	expect(quickPicks(['python3'], apps, [slack, python])).toEqual([])
	expect(quickPicks(['python3'], apps, [slack, python, slack])).toEqual([])
	expect(quickPicks([], apps, [slack, python, { kind: 'integration', id: 's3' }])).toEqual([])
})
