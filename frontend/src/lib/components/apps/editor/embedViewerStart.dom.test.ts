import { readFileSync } from 'fs'
import { afterEach, expect, it, vi } from 'vitest'

const relayScript = readFileSync('src/app.html', 'utf8')
	.split('<script>')
	.map((s) => s.split('</script>')[0])
	.find((s) => s.includes('wm_embed_relay'))!

const START = 'window.started = "direct"'
const RELAYED = 'window.started = "relay"'

/** Runs app.html's relay script as the sandboxed viewer would, up to the start of the app. */
async function startViewer(refused: RegExp) {
	document.head.innerHTML = '<link rel="modulepreload" href="/_app/immutable/entry/start.js">'
	document.body.innerHTML = `<div><template id="wm-held-start"><script>${START}</script></template></div>`
	const fetch = vi.fn(async (url: string, _init?: RequestInit) => {
		if (refused.test(url)) throw new TypeError('redirected to the login page')
		const type = url.includes('/api/') ? 'text/plain' : 'text/javascript'
		return new Response('', { headers: { 'content-type': type } })
	})
	const frame: any = {
		fetch,
		parent: {
			// The embedder answers with the source of the viewer's end of the relay.
			postMessage: (_msg: unknown, _origin: string, [port]: MessagePort[]) =>
				port.postMessage(
					`return { boot: (start) => (start.text = ${JSON.stringify(RELAYED)}), fetch: () => 'relayed' }`
				)
		}
	}
	const onLoaded: (() => void)[] = []
	new Function('self', 'window', 'location', 'addEventListener', relayScript)(
		{ origin: 'null' },
		frame,
		new URL('https://wm.example.com/public/ws/s?wm_embed=1'),
		(_: string, listener: () => void) => onLoaded.push(listener)
	)
	onLoaded.forEach((listener) => listener())
	await vi.waitFor(() => expect(document.querySelector('div > script')).not.toBeNull())
	return { fetch, frame, start: document.querySelector('div > script')!.textContent }
}

afterEach(() => vi.restoreAllMocks())

it('starts the app directly when nothing refuses its modules', async () => {
	expect((await startViewer(/^$/)).start).toBe(START)
})

it('starts the app through the relay, once, when a proxy refuses its modules', async () => {
	const { fetch, start } = await startViewer(/_app/)
	expect(start).toBe(RELAYED)
	// An entry module cached by the embedding page would hide the refusal.
	for (const [, init] of fetch.mock.calls) expect(init?.cache).toBe('no-store')
})

it("answers SvelteKit's version check without a request", async () => {
	const { fetch, frame } = await startViewer(/^$/)
	const requests = fetch.mock.calls.length
	expect((await frame.fetch('/_app/version.json')).ok).toBe(false)
	expect(fetch.mock.calls.length).toBe(requests)
})
