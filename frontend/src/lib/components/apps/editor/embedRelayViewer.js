// @ts-nocheck: not a module of the app, but text run as a function body where `port` is in scope.
// The viewer's end of `embedRelay.ts`, which sends this file as text: the viewer runs it when its
// own requests fail, so it can load nothing itself. It is the body of a function taking `port`.

let nextId = 0
const pending = new Map()
port.onmessage = ({ data }) => pending.get(data.id)?.(data)

const resolveUrl = (url) => new URL(url, location.href)
const isOurs = (url) => url.origin === location.origin && /^\/(api|_app)\//.test(url.pathname)

// ---------------------------------- requests ----------------------------------

const directFetch = window.fetch

async function relayFetch(input, init) {
	const req = new Request(input, init)
	if (!isOurs(new URL(req.url))) return directFetch(req)
	const body = req.method === 'GET' ? undefined : await req.arrayBuffer()
	req.signal.throwIfAborted()
	return new Promise((resolve, reject) => {
		const id = nextId++
		let controller
		const abort = () => {
			if (pending.delete(id)) port.postMessage({ id, abort: true })
		}
		const stream = new ReadableStream({ start: (c) => (controller = c), cancel: abort })
		const fail = (error) => {
			reject(error)
			controller.error(error)
		}
		req.signal.addEventListener('abort', () => {
			abort()
			fail(req.signal.reason)
		})
		pending.set(id, (m) => {
			if (m.status) {
				const { status, statusText, contentType } = m
				const headers = contentType ? { 'content-type': contentType } : {}
				const content = [204, 205, 304].includes(status) ? null : stream
				resolve(new Response(content, { status, statusText, headers }))
			} else if (m.chunk) {
				controller.enqueue(m.chunk)
			} else {
				pending.delete(id)
				if (m.error) fail(new TypeError(m.error))
				else controller.close()
			}
		})
		port.postMessage({ id, url: req.url, method: req.method, headers: [...req.headers], body })
	})
}

// What JobLoader uses of it. Like it, its callers reopen a stream that ended, so this does not.
class RelayEventSource extends EventTarget {
	#aborter = new AbortController()
	readyState = 0
	constructor(url) {
		super()
		this.url = resolveUrl(url).href
		this.#run()
	}
	close() {
		this.readyState = 2
		this.#aborter.abort()
	}
	#emit(event) {
		this['on' + event.type]?.(event)
		this.dispatchEvent(event)
	}
	async #run() {
		try {
			const res = await relayFetch(this.url, { signal: this.#aborter.signal })
			if (!res.ok) throw new Error(`Unexpected status ${res.status}`)
			this.readyState = 1
			this.#emit(new Event('open'))
			const reader = res.body.pipeThrough(new TextDecoderStream()).getReader()
			let buffer = ''
			for (let r = await reader.read(); !r.done; r = await reader.read()) {
				let from = Math.max(0, buffer.length - 1)
				buffer += r.value
				for (let end; (end = buffer.indexOf('\n\n', from)) >= 0; from = 0) {
					const lines = buffer.slice(0, end).split('\n')
					buffer = buffer.slice(end + 2)
					const data = lines
						.filter((l) => l.startsWith('data:'))
						.map((l) => l.replace(/^data: ?/, ''))
					if (data.length && this.readyState === 1) {
						this.#emit(new MessageEvent('message', { data: data.join('\n') }))
					}
				}
			}
		} catch (e) {
			if (this.readyState !== 2) console.warn('Relayed event stream failed', e)
		}
		if (this.readyState === 2) return
		this.readyState = 2
		this.#emit(new Event('error'))
	}
}

// ----------------------------------- modules -----------------------------------

const modules = new Map()

/** The `blob:` URL of a module whose static imports are `blob:` URLs too. They cannot form a
 * cycle: the build refuses one (`assertAcyclicChunks`). */
function loadModule(url) {
	if (!modules.has(url)) {
		const loading = new Promise((resolve, reject) => {
			const id = nextId++
			pending.set(id, (m) => {
				pending.delete(id)
				if (m.error) reject(new TypeError(m.error))
				else resolve(m.parts)
			})
			port.postMessage({ id, url, module: true })
		})
			.then((parts) => Promise.all(parts.map((p) => (p.dep ? loadModule(p.dep) : p))))
			.then((parts) => URL.createObjectURL(new Blob(parts, { type: 'text/javascript' })))
		loading.catch(() => modules.delete(url))
		modules.set(url, loading)
	}
	return modules.get(url)
}

function loadStylesheet(href) {
	const style = document.createElement('style')
	const loaded = (async () => {
		const res = await relayFetch(href)
		if (!res.ok || !res.headers.get('content-type')?.includes('css')) {
			throw new Error(`Could not load ${href}: ${res.status}`)
		}
		style.textContent = await res.text()
	})()
	return { style, loaded }
}

/** Starts the app again, its modules and stylesheets taken from the embedder. */
function boot() {
	window.__wmImport = async (base, specifier) => {
		let url = specifier
		try {
			url = new URL(specifier, base)
		} catch {}
		return import(url.pathname?.startsWith('/_app/') ? await loadModule(url.href) : String(url))
	}
	// Vite adds a <link> per dependency of a dynamic import, and waits for the stylesheets.
	const { head } = document
	const append = head.appendChild.bind(head)
	head.appendChild = (node) => {
		if (node.tagName !== 'LINK' || !isOurs(resolveUrl(node.href))) return append(node)
		if (node.rel === 'stylesheet') {
			const { style, loaded } = loadStylesheet(node.href)
			append(style)
			loaded.then(
				() => node.dispatchEvent(new Event('load')),
				() => node.dispatchEvent(new Event('error'))
			)
		} else if (node.rel === 'modulepreload') {
			loadModule(node.href).catch(() => {})
		}
		return node
	}
	document.querySelectorAll('link[rel="stylesheet"]').forEach((link) => {
		const { style, loaded } = loadStylesheet(link.href)
		link.replaceWith(style)
		loaded.catch((e) => console.error(e))
	})
	// SvelteKit's start script, which imports the entry modules and reads its own parent element.
	const start = [...document.scripts].find((s) => /\bkit\.start\(/.test(s.text))
	const script = document.createElement('script')
	script.text = start.text.replace(/\bimport\(/g, '__wmImport(location.href,')
	start.after(script)
}

return { fetch: relayFetch, EventSource: RelayEventSource, boot }
