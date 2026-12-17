import { describe, expect, it } from 'vitest'
import type { McpWorkspaceAccess } from '$lib/gen'
import type { McpAccess } from './McpAccessPicker.svelte'
import {
	accessLabel,
	connectionLevel,
	defaultConnection,
	narrows,
	restricted,
	servedOn,
	toolsetLevel
} from './workspaceAccess'

const ws = (id: string, access: McpWorkspaceAccess['access']): McpWorkspaceAccess => ({
	id,
	name: id,
	access,
	restricted: false
})

describe('defaultConnection', () => {
	it('covers every workspace as soon as one serves the session toolset', () => {
		expect(defaultConnection([ws('a', 'runnables'), ws('b', 'read_only')]).all).toBe(true)
		expect(defaultConnection([]).all).toBe(true)
	})
	it('preselects one workspace when all of them are tools', () => {
		const one = { all: false, picked: ['a'], oneEach: false }
		expect(defaultConnection([ws('a', 'runnables')])).toEqual(one)
		expect(defaultConnection([ws('x', 'off'), ws('a', 'runnables')])).toEqual(one)
		const several = defaultConnection([ws('a', 'runnables'), ws('b', 'runnables')])
		expect(several).toEqual({ ...one, oneEach: true })
	})
})

it('names the lower of the picked access and the workspace one', () => {
	expect(accessLabel(ws('a', 'build_and_run'), 'read_run')).toBe('Read and run')
	expect(accessLabel(ws('a', 'read_and_run'), 'full')).toBe('Read and run')
	expect(accessLabel(ws('a', 'read_and_run'), 'read')).toBe('Read only')
	expect(accessLabel({ ...ws('a', 'runnables'), runnables: 12 }, 'full')).toBe(
		'12 scripts and flows as tools'
	)
	const edits = ws('a', 'run_and_edit')
	expect(accessLabel(edits, 'full')).toBe('Everything your role allows')
	expect(restricted(edits, 'full')).toBe(true)
	expect(restricted(edits, 'read_run')).toBe(false)
	expect(accessLabel(ws('a', 'run_and_edit'), 'read_run')).toBe('Read and run')
	expect(accessLabel(ws('a', 'read_only'), 'read_run')).toBe('Read only')
	expect(accessLabel(ws('a', 'read_only'), 'selected')).toBe('Not available')
	expect(accessLabel(ws('a', 'runnables'), 'read')).toBe('Not available')
})

it('serves a tools workspace only to a connection covering it alone', () => {
	const tools = ws('a', 'runnables')
	const session = ws('b', 'read_only')
	expect(servedOn([tools], false, 'full')).toEqual([tools])
	expect(servedOn([tools], true, 'full')).toEqual([])
	expect(servedOn([tools], true, 'read')).toEqual([])
	expect(servedOn([tools, session], false, 'full')).toEqual([session])
})

it('lists the session tools of the lower of the picked access and the workspace one', () => {
	expect(toolsetLevel(ws('a', 'build_and_run'), 'full')).toBe('full')
	expect(toolsetLevel(ws('a', 'run_and_edit'), 'full')).toBe('full')
	expect(toolsetLevel(ws('a', 'read_and_run'), 'full')).toBe('read_run')
	expect(toolsetLevel(ws('a', 'read_only'), 'read_run')).toBe('read')
	expect(toolsetLevel(ws('a', 'build_and_run'), 'read')).toBe('read')
	expect(toolsetLevel(ws('a', 'runnables'), 'full')).toBeUndefined()
	expect(toolsetLevel(ws('a', 'build_and_run'), 'selected')).toBeUndefined()
})

describe('narrows', () => {
	it('flags a workspace giving less or other than the pick', () => {
		expect(narrows(ws('a', 'build_and_run'), 'full')).toBe(false)
		expect(narrows(ws('a', 'read_and_run'), 'full')).toBe(true)
		expect(narrows(ws('a', 'run_and_edit'), 'full')).toBe(true)
		expect(narrows(ws('a', 'read_only'), 'read_run')).toBe(true)
		expect(narrows(ws('a', 'read_only'), 'read')).toBe(false)
		expect(narrows(ws('a', 'runnables'), 'full')).toBe(true)
		expect(narrows(ws('a', 'read_only'), 'selected')).toBe(true)
		expect(narrows(ws('a', 'off'), 'read')).toBe(true)
		const partial = { ...ws('a', 'build_and_run'), restricted: true }
		expect(narrows(partial, 'full')).toBe(true)
		expect(narrows(partial, 'read_run')).toBe(false)
	})
})

describe('connectionLevel', () => {
	const level = (served: McpWorkspaceAccess[], picked: McpAccess = 'full') => {
		const { label, less } = connectionLevel(served, picked)
		return [label, less]
	}
	it('shows the highest level a workspace gives, and whether another gives less', () => {
		expect(level([ws('a', 'read_only')])).toEqual(['Read only', false])
		expect(level([ws('a', 'read_only'), ws('b', 'read_only')])).toEqual(['Read only', false])
		expect(level([ws('a', 'read_only'), ws('b', 'read_and_run')])).toEqual(['Read and run', true])
		expect(level([ws('a', 'build_and_run'), ws('b', 'read_only')])).toEqual([
			'Everything your role allows',
			true
		])
		expect(level([ws('a', 'build_and_run'), ws('b', 'build_and_run')])).toEqual([
			'Everything your role allows',
			false
		])
		expect(level([ws('a', 'run_and_edit')])).toEqual(['Everything your role allows', true])
	})
	it('caps it at what the client asked for', () => {
		expect(level([ws('a', 'build_and_run'), ws('b', 'read_only')], 'read')).toEqual([
			'Read only',
			false
		])
	})
})
