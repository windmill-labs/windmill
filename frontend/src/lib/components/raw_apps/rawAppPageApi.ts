/**
 * The page's half of the shims in `raw_app_wrapper_html` (apps.rs) for what the browser refuses
 * a sandboxed, cross-origin app: the File System Access pickers, notifications, camera and
 * microphone. This page
 * calls the real API. Its objects cannot be posted to another origin, so they stay here and the
 * app addresses them by id. The ids are per port, so an app reaches only what its own viewer
 * picked for it. The browser's prompts still apply, but it records their answers for this page's
 * origin: notifications allowed in one app are allowed in every app.
 */
import { captureForApp } from './rawAppMedia'

const PICKERS = ['showOpenFilePicker', 'showSaveFilePicker', 'showDirectoryPicker']

const HANDLE_METHODS = ['queryPermission', 'requestPermission', 'isSameEntry', 'remove']
const METHODS = {
	file: [...HANDLE_METHODS, 'getFile', 'createWritable'],
	directory: [
		...HANDLE_METHODS,
		'getFileHandle',
		'getDirectoryHandle',
		'removeEntry',
		'resolve',
		'values'
	],
	stream: ['write', 'close', 'abort'],
	notification: ['close'],
	media: ['connect', 'stopTrack', 'applyConstraints', 'close']
}

type Request = { id: number; release?: number; target?: number; method: string; args: any[] }

/** Answers with a function that stops serving. Call it once the app's document is gone: an app
 * can hand its end of the port to a popup, which would go on raising prompts and reading picked
 * files after the viewer left. */
export function serveRawAppPageApi(port: MessagePort, appPath: string): () => void {
	const targets = new Map<number, { kind: keyof typeof METHODS; object: any }>()
	let lastTarget = 0
	let stopped = false
	function register(kind: keyof typeof METHODS, object: any): number {
		targets.set(++lastTarget, { kind, object })
		return lastTarget
	}

	function encode(value: any): any {
		if (Array.isArray(value)) return value.map(encode)
		if (value?.kind === 'file' || value?.kind === 'directory') {
			return { wmHandle: register(value.kind, value), kind: value.kind, name: value.name }
		}
		if (typeof value?.getWriter === 'function') {
			return { wmStream: register('stream', value) }
		}
		return value
	}
	const decode = (value: any) =>
		typeof value?.wmHandle === 'number' ? targets.get(value.wmHandle)?.object : value

	/** The browser shows this page's origin as the sender, so the app's path comes first,
	 * where a long body cannot push it out of view. No icon or
	 * image: this page would fetch the URL with the viewer's cookies, which the app cannot. */
	function notify(key: number, title: string, options: NotificationOptions = {}) {
		const { body, tag, lang, dir, silent, requireInteraction } = options
		const notification = new Notification(title, {
			body: body ? `${appPath}\n${body}` : appPath,
			tag: tag ? `${appPath}:${tag}` : undefined,
			lang,
			dir,
			silent,
			requireInteraction
		})
		const id = register('notification', notification)
		for (const event of ['show', 'click', 'close', 'error']) {
			notification.addEventListener(event, () => {
				if (event === 'click') window.focus()
				if (event === 'close') targets.delete(id)
				port.postMessage({ notification: key, event })
			})
		}
		return id
	}

	async function capture(constraints: MediaStreamConstraints) {
		// Set below before any track can end: the app hears of none before it has the answer.
		let wmMedia = 0
		const { offer, tracks, target } = await captureForApp(constraints, (mid) =>
			port.postMessage({ media: wmMedia, event: 'ended', mid })
		)
		// The viewer can answer the prompt after leaving the app.
		if (stopped) target.close()
		wmMedia = register('media', target)
		return { wmMedia, offer, tracks }
	}

	async function run({ target, method, args }: Request): Promise<any> {
		if (target === undefined) {
			if (method === 'requestNotificationPermission') return Notification.requestPermission()
			if (method === 'notify') return notify(args[0], args[1], args[2])
			if (method === 'getUserMedia') return capture(args[0])
			if (method === 'enumerateDevices') {
				return (await navigator.mediaDevices.enumerateDevices()).map((d) => d.toJSON())
			}
			if (!PICKERS.includes(method)) throw new TypeError(`Unknown method ${method}`)
			const options = { ...args[0] }
			if (options.startIn !== undefined) options.startIn = decode(options.startIn)
			return (window as any)[method](options)
		}
		const { kind, object } = targets.get(target) ?? {}
		if (!kind || !METHODS[kind].includes(method)) throw new TypeError(`Unknown method ${method}`)
		if (method === 'values') {
			const children: any[] = []
			for await (const child of object.values()) children.push(child)
			return children
		}
		if (method === 'close' || method === 'abort') targets.delete(target)
		return object[method](...args.map(decode))
	}

	port.onmessage = async (event: MessageEvent<Request>) => {
		const { id, release } = event.data
		if (release !== undefined) {
			// Only file handles are released: a capture dropped here would outlive the app.
			const kind = targets.get(release)?.kind
			if (kind === 'file' || kind === 'directory') targets.delete(release)
			return
		}
		try {
			port.postMessage({ id, result: encode(await run(event.data)) })
		} catch (e: any) {
			port.postMessage({ id, error: { name: e?.name, message: e?.message } })
		}
	}

	return () => {
		stopped = true
		port.close()
		for (const { kind, object } of targets.values()) if (kind === 'media') object.close()
	}
}
