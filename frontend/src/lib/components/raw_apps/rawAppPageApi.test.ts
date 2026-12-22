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
	expect(picked.result).toEqual([{ wmHandle: 1, kind: 'file', name: 'a.txt' }])
	expect((await app({ target: 1, method: 'getFile', args: [] })).result).toBe('contents')

	expect((await app({ target: 1, method: 'move', args: ['b'] })).error.name).toBe('TypeError')
	expect((await app({ method: 'open', args: ['/'] })).error.name).toBe('TypeError')
	expect((await connect()({ target: 1, method: 'getFile', args: [] })).error.name).toBe('TypeError')
	expect(move).not.toHaveBeenCalled()
	expect(getFile).toHaveBeenCalledTimes(1)
})

it('turns the camera off when the app is left, even while its prompt is open', async () => {
	const camera = () => {
		const track = { kind: 'video', stop: vi.fn(), addEventListener() {} }
		return { track, getTracks: () => [track] }
	}
	const [running, prompted] = [camera(), camera()]
	let answerPrompt = (_: unknown) => {}
	const getUserMedia = vi
		.fn()
		.mockResolvedValueOnce(running)
		.mockReturnValueOnce(new Promise((resolve) => (answerPrompt = resolve)))
	vi.stubGlobal('navigator', { mediaDevices: { getUserMedia } })
	vi.stubGlobal(
		'RTCPeerConnection',
		class {
			iceGatheringState = 'complete'
			addTrack() {}
			addEventListener() {}
			async setLocalDescription() {}
			getTransceivers = () => []
			close() {}
		}
	)
	const { port1, port2 } = new MessageChannel()
	const stop = serveRawAppPageApi(port2, 'u/a/app')
	const answered = new Promise((resolve) => (port1.onmessage = resolve))
	port1.postMessage({ id: 1, method: 'getUserMedia', args: [{ video: true }] })
	await answered
	port1.postMessage({ release: 1 })
	port1.postMessage({ id: 2, method: 'getUserMedia', args: [{ video: true }] })
	await vi.waitFor(() => expect(getUserMedia).toHaveBeenCalledTimes(2))

	stop()
	expect(running.track.stop).toHaveBeenCalled()
	answerPrompt(prompted)
	await vi.waitFor(() => expect(prompted.track.stop).toHaveBeenCalled())
})
