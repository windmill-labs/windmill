import { describe, expect, it } from 'vitest'
import { relayRequest, splitModule } from './embedRelay'

const ORIGIN = 'https://wm.example.com'
const relay = (msg: Parameters<typeof relayRequest>[0], token: string | null = 'embed') =>
	relayRequest(msg, token, 'ws', ORIGIN)

describe('relayRequest', () => {
	it.each([
		'/api/w/other/jobs_u/get/1',
		'/api/users/whoami',
		'/api/w/ws/../../users/whoami',
		'/api/w/ws/..%2f..%2fusers/whoami',
		'/_app/immutable/%2e%2e/%2e%2e/api/users/whoami',
		'https://elsewhere.com/api/w/ws/jobs_u/get/1',
		'//elsewhere.com/_app/immutable/x.js',
		'/user/settings'
	])('refuses %s', (url) => expect(relay({ url })).toBeUndefined())

	// Without a bearer the backend falls back to the viewer's session cookie.
	it.each([
		['embed', 'Bearer embed'],
		[null, 'Bearer anonymous'],
		['', 'Bearer anonymous']
	])('always sends a bearer of its own (token %j)', (token, expected) => {
		const headers = [
			['authorization', ''],
			['x-forwarded-host', 'evil'],
			['content-type', 'application/json']
		]
		const req = relay({ url: '/api/w/ws/apps_u/x', method: 'POST', headers }, token)
		expect([...(req!.init.headers as Headers)]).toEqual([
			['authorization', expected],
			['content-type', 'application/json']
		])
	})
})

it('splits a module at each import', async () => {
	const source =
		'import{a}from"./a.js";const b=()=>import("./b.js"),c=import.meta.url;export*from"../c.js"'
	expect(await splitModule(source, `${ORIGIN}/_app/x/m.js`)).toEqual([
		'import{a}from"',
		{ dep: `${ORIGIN}/_app/x/a.js` },
		'";const b=()=>',
		`__wmImport("${ORIGIN}/_app/x/m.js",`,
		'"./b.js"),c=',
		`({url:"${ORIGIN}/_app/x/m.js"})`,
		'.url;export*from"',
		{ dep: `${ORIGIN}/_app/c.js` },
		'"'
	])
})
