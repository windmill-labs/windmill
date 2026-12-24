<script lang="ts">
	import type { UserExt } from '$lib/stores'
	import type RawAppBackgroundRunner from './RawAppBackgroundRunner.svelte'
	import type { Runnable } from './rawAppPolicy'
	import { getContext, onMount, untrack } from 'svelte'
	import {
		RAW_APP_ALLOW,
		RAW_APP_SANDBOX_FLAGS,
		applyRawAppStorageOp,
		rawAppStorageKey,
		rawAppCtx,
		readRawAppStorage,
		unsandboxedRawAppHtml
	} from './utils'
	import { serveRawAppPageApi } from './rawAppPageApi'
	import { randomSecret } from '$lib/utils/uuid'
	import { apiPath } from '$lib/apiPathParams'

	// Per-mount secret proving a `windmill:ready` came from the document we loaded.
	// It is the only thing authenticating that document — a port proves nothing,
	// since any sender can transfer one — so it must not be guessable.
	const handshakeNonce = randomSecret()

	interface Props {
		workspace: string
		user: UserExt | undefined
		secret: string | undefined
		path: string
		runnables: Record<string, Runnable>
		/** Called with the bundle's iframe once it is mounted. The session recorder
		 * (publish flow) needs it to read the app's DOM, which is only possible on
		 * the unsandboxed path. */
		oniframe?: (iframe: HTMLIFrameElement | undefined) => void
		/** Mirror the app's own route into the page URL's hash, and start from it, its
		 * `document.title` into the page's, and hand it the page's query. Off where the app is
		 * embedded in a page that is not its own (an AI session preview tab, the demo
		 * recorder), since there the address and title belong to that page. */
		ownsPageUrl?: boolean
	}

	let { workspace, user, secret, path, runnables, oniframe, ownsPageUrl = true }: Props = $props()
	const pageHash = () => (ownsPageUrl ? window.location.hash : '')
	const appCtx = (u: UserExt | undefined) =>
		rawAppCtx(u, workspace, path, ownsPageUrl ? window.location.search : '')

	$effect(() => {
		const el = unsandboxed ? iframe : undefined
		oniframe?.(el)
		// Withdraw it on teardown: a consumer that keeps the reference (the session
		// recorder) would otherwise go on addressing a document that is gone.
		return () => oniframe?.(undefined)
	})

	let iframe = $state() as HTMLIFrameElement | undefined
	// White behind apps that set no background of their own, but only once the document
	// has loaded: before that it would flash under a dark app.
	let loadedSrc: string | undefined = $state(undefined)

	// The job bridge reaches the generated client and the app shell's stores, which the
	// bundle's first paint does not need, so it loads alongside the bundle. Requests the
	// bundle sends before it mounts are queued and handed over in order.
	const runnerModule = import('./RawAppBackgroundRunner.svelte')
	let runner: ReturnType<typeof RawAppBackgroundRunner> | undefined = $state()
	let queuedForRunner: MessageEvent[] = []
	$effect(() => {
		if (!runner) return
		const queued = queuedForRunner
		queuedForRunner = []
		for (const event of queued) runner.handleMessage(event)
	})

	// If the job bridge cannot load (offline, or a chunk a redeploy removed), the bundle
	// still paints, so its requests are answered with an error rather than left pending.
	let runnerFailed = false
	let requestRefused = $state(false)
	function refuseRequest(event: MessageEvent) {
		const data = event.data
		if (typeof data?.type !== 'string' || data.reqId === undefined) return
		requestRefused = true
		;(event.source as Window | null)?.postMessage(
			{
				type: data.type + 'Res',
				reqId: data.reqId,
				error: true,
				result: { message: 'Could not load the app runtime, reload the page to try again' }
			},
			'*'
		)
	}
	runnerModule.catch((e) => {
		console.error('Could not load the raw app job bridge', e)
		runnerFailed = true
		const queued = queuedForRunner
		queuedForRunner = []
		for (const event of queued) refuseRequest(event)
	})

	// Get initial hash from parent URL to pass to the iframe
	let initialHash = ''

	// WIN-2006: unless the publisher opted into sandbox isolation, run the bundle
	// same-origin with full access (the default); otherwise the opaque-origin sandbox.
	const unsandboxedCtx = getContext<{ value: boolean }>('IS_APP_UNSANDBOXED')
	let unsandboxed = $derived(unsandboxedCtx?.value ?? false)

	// Viewer-scoped frontend SDK token (PublicAppFrame mints it after the viewer
	// consents). Sandbox-only, so it reaches the bundle through the handshake
	// below — the unsandboxed wrapper never carries a credential.
	const sdkTokenCtx = getContext<{ value: string | undefined }>('RAW_APP_SDK_TOKEN')
	// Unsandboxed (the default) must match the pre-isolation viewer exactly: NO
	// sandbox attribute (a same-origin blob with full session — an attribute would
	// only break leftover features like unsandboxed popups for OAuth flows, while
	// adding no isolation). The sandboxed path keeps the restrictive attribute; the
	// wrapper document's `CSP: sandbox` response header enforces the opaque origin
	// regardless.
	let sandboxAttr = $derived(unsandboxed ? undefined : RAW_APP_SANDBOX_FLAGS)

	// WIN-2006: source of the bundle iframe.
	// - DEFAULT (isolated): a real API URL serving a sandboxed, opaque-origin
	//   document (`CSP: sandbox` response header + the iframe sandbox attribute),
	//   so a malicious bundle can never reach the authenticated Windmill origin
	//   (no cookie, no window.parent). Root-relative so it resolves against the
	//   real host even when this component itself runs inside an opaque viewer
	//   (where `location.origin` is "null"). Context — and, when the viewer
	//   approved SDK scopes, the viewer-scoped token — is handed over via
	//   postMessage, never baked into the document.
	// - UNSANDBOXED (the default — publisher did not opt into isolation): a
	//   client-built blob: wrapper (same-origin with the SPA) loaded with `allow-same-origin`,
	//   so relative `fetch('/api/...')` and the session cookie work. The backend
	//   `.html` is ALWAYS sandboxed, so we must build the same-origin wrapper here
	//   rather than relax a real-origin endpoint a victim could be linked to.
	let iframeSrc = $derived.by(() => {
		if (!secret || typeof window === 'undefined') return undefined
		if (unsandboxed) {
			// untrack(user) so userStore refreshes don't regenerate the blob URL and
			// reload the iframe (losing state); ctx is only needed for initial render.
			// Always pass the wrapper object — pre-sandbox bundles rely on
			// `window.ctx.workspace` even for anonymous viewers (ctx.ctx undefined).
			const u = untrack(() => user)
			const html = unsandboxedRawAppHtml(
				workspace,
				secret,
				appCtx(u),
				window.location.origin,
				pageHash()
			)
			return URL.createObjectURL(new Blob([html], { type: 'text/html' }))
		}
		// `wm_coep` (embed-in-cross-origin-isolated-page opt-in) must be propagated
		// to the wrapper document: under a COEP `require-corp` embedder, a nested
		// document is only allowed to load if it asserts COEP itself, so the
		// backend adds the header when the flag is present. Also request it when
		// this document is itself cross-origin isolated without the flag (a proxy
		// adding COOP/COEP to the whole site) — the wrapper would otherwise be
		// blocked outright.
		const coep =
			new URLSearchParams(window.location.search).has('wm_coep') || window.crossOriginIsolated
				? 'wm_coep=1&'
				: ''
		// wm_hs: the handshake nonce, readable only by the document we load here —
		// see `respondCtx` for what it gates.
		return apiPath`/api/w/${workspace}/apps_u/get_data/v/${secret}.html?${coep}wm_hs=${handshakeNonce}`
	})

	let stopPageApi: (() => void) | undefined = undefined
	// Our wrapper says `windmill:ready` before its `load`. A `load` without one is another
	// document the app navigated the frame to, and the app's access ends with it.
	let readyBeforeLoad = false
	function onFrameLoad() {
		loadedSrc = iframeSrc
		if (!readyBeforeLoad) stopPageApi?.()
		readyBeforeLoad = false
	}
	$effect(() => {
		iframeSrc
		return () => stopPageApi?.()
	})

	// Revoke blob: URLs (unsandboxed path) when they change or on unmount.
	$effect(() => {
		const url = iframeSrc
		return () => {
			if (url && url.startsWith('blob:')) URL.revokeObjectURL(url)
		}
	})

	// Persistence for the bundle's (opaque-origin) localStorage, backed by a store
	// scoped PER APP (keyed by workspace + app path) so one sandboxed app can't read
	// or clobber another's (even two apps at the same path in different workspaces). On a real origin (workspace viewer, public page — even when
	// that page sits inside someone else's iframe) it reads/writes real localStorage
	// directly. Only inside an opaque frame (the Windmill embed viewer), where Web
	// Storage throws, does it relay per-key ops up to the embedder, the persistence
	// authority. `framed` therefore probes storage rather than just `window.parent`:
	// an externally-embedded public page is framed too, but its parent is not the
	// Windmill embedder and would never answer the relay (leaving the bundle without
	// ctx). The snapshot is handed to the bundle before it evaluates so its
	// localStorage is hydrated synchronously.
	const SHARED_LS_KEY = rawAppStorageKey(workspace, path)
	function storageAccessible(): boolean {
		try {
			localStorage.getItem(SHARED_LS_KEY)
			return true
		} catch (_) {
			return false
		}
	}
	const framed = typeof window !== 'undefined' && window.parent !== window && !storageAccessible()
	let bundleStorage: Record<string, string> | undefined = undefined
	let pendingReady = false
	// The `windmill:ready` we could not answer yet (storage still loading). Holding
	// the port is what makes the deferred reply safe: it stays bound to the document
	// that sent it even if the frame is navigated while we wait.
	let pendingNonce: string | undefined = undefined
	let pendingPort: MessagePort | undefined = undefined

	/** The nonce authenticates the asker: it lives in our URL, which a document
	 * navigated into the frame can't read. Replying on the port that document
	 * transferred then keeps the answer from landing in whatever document is
	 * active by the time we reply. Both are needed. */
	function respondCtx(nonceEcho?: string, port?: MessagePort) {
		// No port means the sender is not a wrapper we served — every one of ours
		// transfers one. Answering anyway would hand the viewer's identity to it.
		if (!port) return
		const sdkToken = nonceEcho === handshakeNonce ? sdkTokenCtx?.value : undefined
		const payload = {
			type: 'windmill:ctx',
			// Same shape as the unsandboxed wrapper: always the object, so
			// `window.ctx.workspace` works for anonymous viewers too. Snapshotted: a
			// caller's `$state` user is a proxy, which postMessage cannot clone.
			ctx: appCtx($state.snapshot(user)),
			initialHash,
			notificationPermission: globalThis.Notification?.permission,
			storage: { local: bundleStorage ?? {}, session: {} },
			// The wrapper turns this into `window.process.env` before it injects the
			// bundle, which is what a bundled `windmill-client` reads at module load.
			// `baseUrl` comes from here because the bundle's own origin is opaque.
			...(sdkToken ? { sdk: { token: sdkToken, baseUrl: window.location.origin, workspace } } : {})
		}
		port.postMessage(payload)
	}

	/** Fetches a bundle file for a sandboxed wrapper whose own request failed: from its
	 * opaque origin it cannot send a proxy's cookie, this page can. Nonce-gated and sent
	 * on the asker's port, as in `respondCtx`. The text enters the sandbox, so it must be
	 * the bundle and not, say, the proxy's login page: no redirect, exact content type. */
	async function respondAsset(ext: unknown, nonceEcho: unknown, port?: MessagePort) {
		if (!port || nonceEcho !== handshakeNonce || (ext !== 'js' && ext !== 'css')) return
		let text: string | undefined = undefined
		try {
			const res = await fetch(apiPath`/api/w/${workspace}/apps_u/get_data/v/${secret}.${ext}`, {
				redirect: 'error'
			})
			const contentType = res.headers.get('content-type')?.split(';')[0].trim()
			if (!res.ok || contentType !== (ext === 'js' ? 'text/javascript' : 'text/css')) {
				throw new Error(`unexpected response: ${res.status} ${contentType}`)
			}
			text = await res.text()
		} catch (e) {
			console.error(`Could not load the raw app's ${ext} bundle`, e)
		}
		port.postMessage(text)
	}

	onMount(() => {
		initialHash = pageHash()
		if (framed) {
			// Pre-fetch the shared store from the embedder.
			try {
				window.parent.postMessage({ type: 'wm_ls_req' }, '*')
			} catch (_) {}
			// If the parent never answers (it isn't the Windmill embedder, e.g. an
			// opaque context created by a third party), don't hold the bundle's ctx
			// hostage: proceed with empty storage. Must beat the backend wrapper's
			// own 1.5s no-ctx fallback.
			const fallback = setTimeout(() => {
				if (bundleStorage === undefined) {
					bundleStorage = {}
					if (pendingReady) {
						pendingReady = false
						respondCtx(pendingNonce, pendingPort)
					}
				}
			}, 750)
			return () => clearTimeout(fallback)
		}
	})

	// The page's own title, put back when the app clears its title or unmounts. Only
	// while the tab still shows the app's: anything else is the page's newer title.
	let pageTitle = ''
	let appTitle: string | undefined = undefined
	function setAppTitle(title: string) {
		if (document.title !== appTitle) pageTitle = document.title
		appTitle = title.trim().slice(0, 200) || pageTitle
		document.title = appTitle
	}
	onMount(() => () => {
		if (appTitle !== undefined && document.title === appTitle) document.title = pageTitle
	})

	$effect(() => {
		function handleMessage(event: MessageEvent) {
			const data = event.data
			// Shared-store hydration from the embedder (public mode only).
			if (framed && event.source === window.parent && data?.type === 'wm_ls_hydrate') {
				bundleStorage = data.data || {}
				if (pendingReady) {
					pendingReady = false
					respondCtx(pendingNonce, pendingPort)
				}
				return
			}
			// Everything else must come from the bundle iframe.
			if (event.source !== iframe?.contentWindow) return
			if (data?.type === 'windmill:ready') {
				// Hand the bundle its context + shared storage before it evaluates.
				const nonceEcho = typeof data.nonce === 'string' ? data.nonce : undefined
				// A new document replaced the one the page API was serving.
				stopPageApi?.()
				readyBeforeLoad = true
				const port = event.ports?.[0]
				if (!framed) {
					bundleStorage = readRawAppStorage(SHARED_LS_KEY)
					respondCtx(nonceEcho, port)
				} else if (bundleStorage !== undefined) {
					respondCtx(nonceEcho, port)
				} else {
					pendingReady = true
					pendingNonce = nonceEcho
					pendingPort = port
				}
			} else if (data?.type === 'windmill:asset') {
				respondAsset(data.ext, data.nonce, event.ports?.[0])
			} else if (data?.type === 'windmill:pageApi') {
				// Nonce-gated as in `respondCtx`: the browser's prompts name this origin,
				// so a document navigated into the frame must not be able to raise them.
				const port = event.ports?.[0]
				if (!port || data.nonce !== handshakeNonce) return
				stopPageApi?.()
				stopPageApi = serveRawAppPageApi(port, path)
			} else if (data?.type === 'wm_ls_op') {
				// The bundle mutated localStorage — apply it to the shared store.
				if (!framed) {
					applyRawAppStorageOp(SHARED_LS_KEY, data)
				} else {
					try {
						window.parent.postMessage(
							{ type: 'wm_ls_op', op: data.op, key: data.key, value: data.value },
							'*'
						)
					} catch (_) {}
				}
			} else if (data?.type === 'windmill:hashchange') {
				// Keep the parent URL hash in sync for shareable URLs.
				// Only a fragment of the current route: anything else would resolve against
				// this page's URL to another path or origin.
				const newHash = typeof data.hash === 'string' ? data.hash : ''
				if (newHash !== '' && !newHash.startsWith('#')) return
				if (ownsPageUrl && window.location.hash !== newHash) {
					history.replaceState(
						null,
						'',
						newHash || window.location.pathname + window.location.search
					)
				}
			} else if (data?.type === 'windmill:title') {
				if (ownsPageUrl) setAppTitle(typeof data.title === 'string' ? data.title : '')
			} else if (runnerFailed) {
				refuseRequest(event)
			} else if (!runner) {
				queuedForRunner.push(event)
			}
		}

		window.addEventListener('message', handleMessage)
		return () => window.removeEventListener('message', handleMessage)
	})
</script>

{#await runnerModule then { default: Runner }}
	<Runner
		bind:this={runner}
		{workspace}
		editor={false}
		{iframe}
		{runnables}
		{path}
		gateJobIds={!unsandboxed}
	/>
{:catch}
	{#if requestRefused}
		<!-- Styled inline: neither app.css nor another chunk can be counted on here. -->
		<div
			role="alert"
			style="position: fixed; top: 12px; left: 50%; transform: translateX(-50%); z-index: 1000; padding: 8px 12px; border: 1px solid #fca5a5; border-radius: 6px; background: #fef2f2; color: #991b1b; font: 13px/1.4 system-ui, sans-serif"
		>
			Could not load the app runtime. Reload the page to try again.
		</div>
	{/if}
{/await}

{#if iframeSrc}
	<!-- `unsandboxed` (the default — publisher did not opt into isolation) adds
	     allow-same-origin and loads a same-origin blob: wrapper, so the bundle runs
	     with full access. The sandboxed path loads the always-CSP-sandboxed backend
	     wrapper, which stays opaque even on direct navigation. -->
	<!-- referrerpolicy (sandboxed only, for exact legacy parity): the hosting page
	     URL can carry a viewer credential (the JWT path segment of share links);
	     without this, the bundle document would see it via document.referrer. -->
	<!-- Styled inline: on the public app routes it renders before app.css, if ever, loads. -->
	<iframe
		bind:this={iframe}
		title="raw-app"
		src={iframeSrc}
		sandbox={sandboxAttr}
		allow={RAW_APP_ALLOW}
		referrerpolicy={unsandboxed ? undefined : 'no-referrer'}
		onload={onFrameLoad}
		style="display: block; width: 100%; height: 100%; border: none"
		style:background={loadedSrc === iframeSrc ? 'white' : 'transparent'}
	></iframe>
{/if}
