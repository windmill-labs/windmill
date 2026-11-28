import { describe, it, expect, beforeEach, afterEach, vi } from 'vitest'
import {
	isBackendApiPath,
	isValidLogoutRedirect,
	parseHttpUrl,
	toRedirectTarget,
	toSameOriginRelativePath
} from './logoutRedirect'
import { hubBaseUrlStore } from './stores'
import { DEFAULT_HUB_BASE_URL } from './hub'

describe('parseHttpUrl', () => {
	it('accepts http and https URLs', () => {
		expect(parseHttpUrl('https://example.com/cb')?.href).toBe('https://example.com/cb')
		expect(parseHttpUrl('http://localhost:1234')?.port).toBe('1234')
	})

	it('rejects other schemes and malformed input', () => {
		expect(parseHttpUrl('javascript:alert(1)//')).toBeUndefined()
		expect(parseHttpUrl('javascript://%0aalert(1)//:80')).toBeUndefined()
		expect(parseHttpUrl('data:text/html,x')).toBeUndefined()
		expect(parseHttpUrl('/relative')).toBeUndefined()
		expect(parseHttpUrl(null)).toBeUndefined()
	})

	it('rejects routes of the backend serving this page', () => {
		vi.stubGlobal('window', { location: { origin: 'http://localhost:3000' } })
		try {
			expect(parseHttpUrl('http://localhost:3000/api/w/ws/x')).toBeUndefined()
			expect(parseHttpUrl('http://localhost:3000/%61pi/w/ws/x')).toBeUndefined()
			expect(parseHttpUrl('http://localhost:3000/runs')?.pathname).toBe('/runs')
			expect(parseHttpUrl('https://example.com/api/cb')?.pathname).toBe('/api/cb')
		} finally {
			vi.unstubAllGlobals()
		}
	})
})

describe('isValidLogoutRedirect', () => {
	beforeEach(() => {
		vi.stubGlobal('window', { location: { origin: 'http://localhost:3000' } })
	})

	afterEach(() => {
		vi.unstubAllGlobals()
	})

	it('accepts same-origin absolute URLs', () => {
		expect(isValidLogoutRedirect('http://localhost:3000/')).toBe(true)
		expect(isValidLogoutRedirect('http://localhost:3000/runs?workspace=foo')).toBe(true)
	})

	it('accepts root-relative paths', () => {
		expect(isValidLogoutRedirect('/foo')).toBe(true)
	})

	it('accepts windmill.dev hosts', () => {
		expect(isValidLogoutRedirect('https://app.windmill.dev/foo')).toBe(true)
	})

	it('rejects non-web schemes whatever host they name', () => {
		vi.stubGlobal('window', { location: { origin: 'https://app.windmill.dev' } })
		const targets = [
			'javascript://windmill.dev/%0aalert(1)',
			'javascript://app.windmill.dev/%0aalert(1)',
			'javascript://hub.windmill.dev/%0aalert(1)',
			'JAVASCRIPT://windmill.dev/%0aalert(1)',
			'JavaScript://app.windmill.dev/%0aalert(1)',
			' javascript://windmill.dev/%0aalert(1)',
			'java\tscript://windmill.dev/%0aalert(1)',
			'data:text/html,<script>alert(1)</script>',
			'data://windmill.dev/x',
			'vbscript://windmill.dev/x',
			'blob:https://app.windmill.dev/x',
			'file://windmill.dev/etc/passwd'
		]
		for (const t of targets) {
			expect(isValidLogoutRedirect(t), t).toBe(false)
			expect(toRedirectTarget(t), t).toBeNull()
		}
		expect(isValidLogoutRedirect('https://app.windmill.dev/runs')).toBe(true)
	})

	it('rejects non-web schemes naming a custom hub host', () => {
		hubBaseUrlStore.set('https://hub.example.com')
		try {
			expect(isValidLogoutRedirect('https://hub.example.com/scripts')).toBe(true)
			expect(isValidLogoutRedirect('javascript://hub.example.com/%0aalert(1)')).toBe(false)
			expect(isValidLogoutRedirect('JAVASCRIPT://hub.example.com/%0aalert(1)')).toBe(false)
			expect(isValidLogoutRedirect('data://hub.example.com/x')).toBe(false)
		} finally {
			hubBaseUrlStore.set(DEFAULT_HUB_BASE_URL)
		}
	})

	it('rejects cross-origin and protocol-relative', () => {
		expect(isValidLogoutRedirect('https://evil.com/')).toBe(false)
		expect(isValidLogoutRedirect('//evil.com')).toBe(false)
	})
})

describe('toSameOriginRelativePath', () => {
	beforeEach(() => {
		// The function reads `window.location.origin` to resolve relative URLs
		// and detect cross-origin targets. The default test env is `node`, so
		// stub a minimal `window` with the origin we want to anchor against.
		vi.stubGlobal('window', { location: { origin: 'http://localhost:3000' } })
	})

	afterEach(() => {
		vi.unstubAllGlobals()
	})

	it('keeps a same-origin URL with a doubled leading slash on this origin', () => {
		expect(toSameOriginRelativePath('http://localhost:3000//evil.example/x')).toBe(
			'/evil.example/x'
		)
		expect(toSameOriginRelativePath('http://localhost:3000/a/..//evil.example')).toBe(
			'/evil.example'
		)
		expect(toRedirectTarget('http://localhost:3000//evil.example')).toBe('/evil.example')
	})

	it('returns same-origin relative paths as-is', () => {
		expect(toSameOriginRelativePath('/a/nucleus/chat')).toBe('/a/nucleus/chat')
		expect(toSameOriginRelativePath('/runs?workspace=foo')).toBe('/runs?workspace=foo')
		expect(toSameOriginRelativePath('/path#fragment')).toBe('/path#fragment')
	})

	it('reduces same-origin full URLs to relative paths', () => {
		expect(toSameOriginRelativePath('http://localhost:3000/a/project-template/test')).toBe(
			'/a/project-template/test'
		)
		expect(
			toSameOriginRelativePath('http://localhost:3000/a/project-template/test?foo=bar#baz')
		).toBe('/a/project-template/test?foo=bar#baz')
	})

	it('rejects cross-origin URLs', () => {
		expect(toSameOriginRelativePath('https://evil.com/path')).toBeNull()
		expect(toSameOriginRelativePath('http://other.windmill.dev/path')).toBeNull()
	})

	it('rejects protocol-relative and back-slash tricks', () => {
		expect(toSameOriginRelativePath('//evil.com')).toBeNull()
		expect(toSameOriginRelativePath('/\\evil.com')).toBeNull()
	})

	it('rejects empty and null inputs', () => {
		expect(toSameOriginRelativePath('')).toBeNull()
		expect(toSameOriginRelativePath(null)).toBeNull()
		expect(toSameOriginRelativePath(undefined)).toBeNull()
	})

	it('rejects values containing control characters', () => {
		expect(toSameOriginRelativePath('/path\r\nSet-Cookie: x=y')).toBeNull()
		expect(toSameOriginRelativePath('/path\x00null')).toBeNull()
	})

	it('resolves rootless inputs against the current origin', () => {
		// Relative-style inputs without a leading slash are not what callers
		// pass us in practice, but resolving them against the current origin
		// is a safe outcome (still same-origin) — better than silently
		// dropping them.
		expect(toSameOriginRelativePath('relative/no/slash')).toBe('/relative/no/slash')
	})

	it('rejects values that exceed the length cap', () => {
		expect(toSameOriginRelativePath('/' + 'a'.repeat(2048))).toBeNull()
	})

	it('handles the SP BASE_URL with no path as same-origin root', () => {
		// When SAML SP libraries send the bare BASE_URL as RelayState default,
		// reducing it to the origin's root path is still safe and same-origin.
		expect(toSameOriginRelativePath('http://localhost:3000')).toBe('/')
		expect(toSameOriginRelativePath('http://localhost:3000/')).toBe('/')
	})
})

describe('backend routes as redirect targets', () => {
	beforeEach(() => {
		vi.stubGlobal('window', { location: { origin: 'http://localhost:3000' } })
	})

	afterEach(() => {
		vi.unstubAllGlobals()
	})

	const backendPaths = [
		'/api/w/ws/jobs/run_wait_result/p/hub/1/x?a=1',
		'/api',
		'/api?x=1',
		'/API/w/ws/x',
		'/%61pi/w/ws/x',
		'/%2561pi/w/ws/x',
		'/./api/w/ws/x',
		'/%2e/api/w/ws/x',
		'/foo/../api/w/ws/x',
		'/foo/%2e%2e/api/w/ws/x',
		'/.//api/w/ws/x',
		'/api%2fw/ws/x',
		'api/w/ws/x',
		'http://localhost:3000/api/w/ws/x',
		'http://localhost:3000/%61pi/w/ws/x'
	]

	it('isBackendApiPath matches api routes only', () => {
		expect(isBackendApiPath('/api/w/x')).toBe(true)
		expect(isBackendApiPath('/%61pi/x')).toBe(true)
		expect(isBackendApiPath('/apis')).toBe(false)
		expect(isBackendApiPath('/apps/get/u/admin/x')).toBe(false)
		expect(isBackendApiPath('/x/api/y')).toBe(false)
		expect(isBackendApiPath('/')).toBe(false)
	})

	it('toSameOriginRelativePath refuses them', () => {
		for (const p of backendPaths) expect(toSameOriginRelativePath(p), p).toBeNull()
	})

	it('isValidLogoutRedirect refuses them, on any accepted host', () => {
		for (const p of backendPaths) expect(isValidLogoutRedirect(p), p).toBe(false)
		expect(isValidLogoutRedirect('https://app.windmill.dev/api/w/ws/x')).toBe(false)
		expect(isValidLogoutRedirect('/\\evil.com')).toBe(false)
	})

	it('toRedirectTarget refuses them and keeps app targets', () => {
		for (const p of backendPaths) expect(toRedirectTarget(p), p).toBeNull()
		expect(toRedirectTarget('/runs?workspace=foo')).toBe('/runs?workspace=foo')
		expect(toRedirectTarget('http://localhost:3000/apps/get/x')).toBe('/apps/get/x')
		expect(toRedirectTarget('https://app.windmill.dev/foo')).toBe('https://app.windmill.dev/foo')
		expect(toRedirectTarget('https://evil.com/foo')).toBeNull()
		expect(toRedirectTarget('//evil.com')).toBeNull()
		expect(toRedirectTarget('javascript:alert(1)')).toBeNull()
		expect(toRedirectTarget(null)).toBeNull()
	})
})
