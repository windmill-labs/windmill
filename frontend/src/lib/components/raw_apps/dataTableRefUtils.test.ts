import { describe, expect, it } from 'vitest'
import { extractDataConfig, withAppDatatableRole } from './dataTableRefUtils'

describe('app data table roles', () => {
	it('keeps one role per data table, and no map once none is left', () => {
		const roles = withAppDatatableRole(undefined, 'main', 'analyst')
		expect(withAppDatatableRole(roles, 'other', 'operator')).toEqual({
			main: 'analyst',
			other: 'operator'
		})
		expect(withAppDatatableRole(roles, 'main', undefined)).toBeUndefined()
	})
})

describe('extractDataConfig', () => {
	it('defaults tables when a data config omits them', () => {
		expect(extractDataConfig({ data: { datatable: 'main', schema: 'public' } })).toEqual({
			tables: [],
			datatable: 'main',
			schema: 'public'
		})
	})
})
