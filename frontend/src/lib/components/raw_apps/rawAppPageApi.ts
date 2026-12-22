/**
 * The page's half of the shims in `raw_app_wrapper_html` (apps.rs) for what the browser refuses
 * a sandboxed, cross-origin app: the File System Access pickers and notifications. This page
 * calls the real API. Its objects cannot be posted to another origin, so they stay here and the
 * app addresses them by id. The ids are per port, so an app reaches only what its own viewer
 * picked for it, and the browser's own permission prompts still apply.
 */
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
	notification: ['close']
}

type Request = { id: number; target?: number; method: string; args: any[] }

export function serveRawAppPageApi(port: MessagePort, appPath: string) {
	const targets: { kind: keyof typeof METHODS; object: any }[] = []

	function encode(value: any): any {
		if (Array.isArray(value)) return value.map(encode)
		if (value?.kind === 'file' || value?.kind === 'directory') {
			const wmHandle = targets.push({ kind: value.kind, object: value }) - 1
			return { wmHandle, kind: value.kind, name: value.name }
		}
		if (typeof value?.getWriter === 'function') {
			return { wmStream: targets.push({ kind: 'stream', object: value }) - 1 }
		}
		return value
	}
	const decode = (value: any) =>
		typeof value?.wmHandle === 'number' ? targets[value.wmHandle]?.object : value

	/** The browser shows this page's origin as the sender, so the app's path is added. No icon or
	 * image: this page would fetch the URL with the viewer's cookies, which the app cannot. */
	function notify(key: number, title: string, options: NotificationOptions = {}) {
		const { body, tag, lang, dir, silent, requireInteraction } = options
		const notification = new Notification(title, {
			body: body ? `${body}\n${appPath}` : appPath,
			tag: tag ? `${appPath}:${tag}` : undefined,
			lang,
			dir,
			silent,
			requireInteraction
		})
		for (const event of ['show', 'click', 'close', 'error']) {
			notification.addEventListener(event, () => {
				if (event === 'click') window.focus()
				port.postMessage({ notification: key, event })
			})
		}
		return targets.push({ kind: 'notification', object: notification }) - 1
	}

	async function run({ target, method, args }: Request): Promise<any> {
		if (target === undefined) {
			if (method === 'requestNotificationPermission') return Notification.requestPermission()
			if (method === 'notify') return notify(args[0], args[1], args[2])
			if (!PICKERS.includes(method)) throw new TypeError(`Unknown method ${method}`)
			const options = { ...args[0] }
			if (options.startIn !== undefined) options.startIn = decode(options.startIn)
			return (window as any)[method](options)
		}
		const { kind, object } = targets[target] ?? {}
		if (!kind || !METHODS[kind].includes(method)) throw new TypeError(`Unknown method ${method}`)
		if (method === 'values') {
			const children: any[] = []
			for await (const child of object.values()) children.push(child)
			return children
		}
		return object[method](...args.map(decode))
	}

	port.onmessage = async (event: MessageEvent<Request>) => {
		const { id } = event.data
		try {
			port.postMessage({ id, result: encode(await run(event.data)) })
		} catch (e: any) {
			port.postMessage({ id, error: { name: e?.name, message: e?.message } })
		}
	}
}
