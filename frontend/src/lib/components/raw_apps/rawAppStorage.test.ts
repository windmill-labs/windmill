import { beforeEach, describe, expect, it } from 'vitest'
import {
	applyRawAppStorageOp,
	RAW_APP_STORAGE_MAX_CHARS,
	rawAppStorageKey,
	readRawAppStorage
} from './rawAppStorage'

const key = rawAppStorageKey('ws', 'u/a/app')

describe('applyRawAppStorageOp', () => {
	beforeEach(() => localStorage.clear())

	it('writes only to an app store', () => {
		expect(applyRawAppStorageOp('token', { op: 'set', key: 'k', value: 'v' })).toBe(false)
		expect(localStorage.getItem('token')).toBeNull()
		expect(applyRawAppStorageOp(key, { op: 'set', key: 'k', value: 'v' })).toBe(true)
		expect(readRawAppStorage(key)).toEqual({ k: 'v' })
	})

	it('drops a write past the per-app bound and still applies removals', () => {
		const half = 'x'.repeat(RAW_APP_STORAGE_MAX_CHARS / 2)
		expect(applyRawAppStorageOp(key, { op: 'set', key: 'a', value: half })).toBe(true)
		expect(applyRawAppStorageOp(key, { op: 'set', key: 'b', value: half })).toBe(false)
		expect(Object.keys(readRawAppStorage(key))).toEqual(['a'])
		expect(applyRawAppStorageOp(key, { op: 'remove', key: 'a' })).toBe(true)
		expect(readRawAppStorage(key)).toEqual({})
	})
})
