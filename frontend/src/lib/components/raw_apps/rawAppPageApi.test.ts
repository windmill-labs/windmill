import { afterEach, expect, it, vi } from 'vitest'
import { serveRawAppPageApi } from './rawAppPageApi'

afterEach(() => vi.unstubAllGlobals())

function connect() {
	const { port1, port2 } = new MessageChannel()
	serveRawAppPageApi(port2, 'u/a/app')
	return (request: { target?: number; method: string; args: any[] }) =>
		new Promise<any>((resolve) => {
			port1.onmessage = (e) => resolve(e.data)
			port1.postMessage({ id: 1, ...request })
		})
}

it('gives an app only listed methods, on handles picked over its own port', async () => {
	const move = vi.fn()
	const getFile = vi.fn(async () => 'contents')
	vi.stubGlobal('showOpenFilePicker', async () => [{ kind: 'file', name: 'a.txt', getFile, move }])

	const app = connect()
	const picked = await app({ method: 'showOpenFilePicker', args: [{}] })
	expect(picked.result).toEqual([{ wmHandle: 0, kind: 'file', name: 'a.txt' }])
	expect((await app({ target: 0, method: 'getFile', args: [] })).result).toBe('contents')

	expect((await app({ target: 0, method: 'move', args: ['b'] })).error.name).toBe('TypeError')
	expect((await app({ method: 'open', args: ['/'] })).error.name).toBe('TypeError')
	expect((await connect()({ target: 0, method: 'getFile', args: [] })).error.name).toBe('TypeError')
	expect(move).not.toHaveBeenCalled()
	expect(getFile).toHaveBeenCalledTimes(1)
})
