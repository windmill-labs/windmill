import { readdirSync, readFileSync } from 'node:fs'
import { dirname, join, relative, resolve } from 'node:path'
import { fileURLToPath } from 'node:url'
import { describe, expect, it } from 'vitest'
import { apiPath, encodePathParam } from './apiPathParams'
import { remoteDeployWorkspace } from './remoteDeploy'

describe('encodePathParam', () => {
	it('keeps slashes in path-like values', () => {
		expect(encodePathParam('path', 'u/admin/my script')).toBe('u/admin/my%20script')
		expect(encodePathParam('path', 'f/folder/a.b_c-d')).toBe('f/folder/a.b_c-d')
	})

	it('encodes query and fragment characters in a path', () => {
		expect(encodePathParam('path', 'u/a/b?x=1')).toBe('u/a/b%3Fx=1')
		expect(encodePathParam('path', 'u/a/b#y')).toBe('u/a/b%23y')
		expect(encodePathParam('email', 'a#b@x.io')).toBe('a%23b@x.io')
	})

	it('keeps non-ASCII names', () => {
		expect(encodePathParam('path', 'u/usér/nom')).toBe('u/us%C3%A9r/nom')
	})

	it('refuses dot segments, plain or percent-encoded', () => {
		for (const v of ['u/../../jobs', '..', 'a/./b', 'a/%2e%2e/b', 'a/.%2E/b']) {
			expect(() => encodePathParam('path', v)).toThrow()
		}
		expect(encodePathParam('path', 'a/...')).toBe('a/...')
	})

	it('encodes a workspace as one segment', () => {
		expect(encodePathParam('workspace', 'acme-1_x')).toBe('acme-1_x')
		expect(encodePathParam('workspace', 'acme/jobs/run?x=1')).toBe('acme%2Fjobs%2Frun%3Fx%3D1')
		expect(() => encodePathParam('workspace', '..')).toThrow()
	})

	it('keeps the proxy route of a remote-deploy workspace', () => {
		const connection = { proxy_key: 'aB3', remote_email: 'a@b.c', connected_at: '' }
		const remote = (ws: string) => remoteDeployWorkspace(ws, connection)
		expect(apiPath`/api/w/${remote('dev')}/flows/create`).toBe(
			'/api/w/dev/remote_deploy/proxy/aB3/flows/create'
		)
		expect(encodePathParam('workspace', remote('a?b'))).toBe('a%3Fb/remote_deploy/proxy/aB3')
		expect(() => encodePathParam('workspace', remote('..'))).toThrow()
		for (const v of [`${remote('dev')}/jobs`, `${remote('dev')}?x=1`, remote('a/b')]) {
			expect(encodePathParam('workspace', v)).toBe(encodeURIComponent(v))
		}
	})

	it('encodes percent signs so they are not decoded twice', () => {
		expect(encodePathParam('path', 'a/%2e%2e%2fb')).toBe('a/%252e%252e%252fb')
	})
})

describe('apiPath', () => {
	it('keeps every value in its own slot', () => {
		const ws = 'acme/jobs/run_wait_result/p/u/x?a=1'
		expect(apiPath`/api/w/${ws}/assets/graph`).toBe(
			'/api/w/acme%2Fjobs%2Frun_wait_result%2Fp%2Fu%2Fx%3Fa%3D1/assets/graph'
		)
		expect(() => apiPath`/w/acme/jobs_u/get/${'id?x'}`).toThrow()
		expect(() => apiPath`/w/acme/apps/get/p/${'u/a/b#c'}`).toThrow()
		expect(apiPath`/w/${'Équipe'}/apps/get/p/${'f/dossier/mon app'}`).toBe(
			'/w/%C3%89quipe/apps/get/p/f/dossier/mon%20app'
		)
		expect(() => apiPath`/w/${'..'}/x`).toThrow()
		expect(() => apiPath`/w/acme/raw_apps/get_data/0/${'u/../../../settings'}`).toThrow()
	})

	it('leaves the query after a literal `?` to the caller', () => {
		const q = new URLSearchParams({ folder: 'a b' })
		expect(apiPath`/w/${'acme'}/assets/graph?${q}`).toBe('/w/acme/assets/graph?folder=a+b')
		expect(apiPath`/w/${'acme'}/apps_u/download_s3_file/${'f/x/app'}?s3=${'a%2Fb'}`).toBe(
			'/w/acme/apps_u/download_s3_file/f/x/app?s3=a%2Fb'
		)
	})
})

// Every API URL whose workspace comes from a variable goes through `apiPath` or
// `encodePathParam`: the generated client encodes its own, a template literal does not.
describe('hand-built API URLs', () => {
	const src = resolve(dirname(fileURLToPath(import.meta.url)), '..')
	const files = (readdirSync(src, { recursive: true }) as string[])
		.filter((f) => /\.(ts|svelte)$/.test(f) && !/\.(test|spec)\.ts$/.test(f))
		.filter((f) => !f.startsWith(join('lib', 'gen')))

	it('encode the workspace segment', () => {
		const offenders: string[] = []
		for (const file of files) {
			const lines = readFileSync(join(src, file), 'utf8').split('\n')
			lines.forEach((line, i) => {
				if (/^\s*(\/\/|\*)/.test(line)) return
				for (const m of line.matchAll(/\/w\/(\$\{|\{\$)/g)) {
					const before = line.slice(0, m.index)
					const after = line.slice(m.index! + m[0].length)
					if (before.includes('apiPath`') || after.startsWith('encodePathParam(')) continue
					offenders.push(`${relative(src, join(src, file))}:${i + 1}`)
				}
			})
		}
		expect(offenders).toEqual([])
	})
})
