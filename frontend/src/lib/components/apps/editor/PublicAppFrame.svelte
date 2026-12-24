<script lang="ts">
	/*
	 * WIN-2006: published apps render arbitrary user-authored markup/JS. When the
	 * publisher opts an app into sandbox isolation (alpha), that untrusted code (a
	 * malicious author, or an XSS bug in the app) must not run with the viewer's
	 * session. How it's contained depends on the app:
	 *
	 *  - Low-code, sandboxed: rendered in an **opaque-origin** (sandboxed, no
	 *    `allow-same-origin`) iframe and handed a **narrowly-scoped embed token** —
	 *    never the session cookie. This component is the embedder (top window:
	 *    authenticates the viewer, mints the token, renders the opaque iframe) and,
	 *    inside that iframe (`wm_embed=1`), the viewer (uses the token as its only
	 *    credential, then renders the app).
	 *  - Raw, sandboxed: rendered directly here as a **single** opaque bundle iframe
	 *    (the author bundle is already isolated in its own opaque iframe); no opaque
	 *    viewer / embed token needed.
	 *  - Unsandboxed: the app runs same-origin with the viewer's full session.
	 *    Rendered directly here. Only for a member of the app's workspace viewing an
	 *    app its publisher left unsandboxed; the embed-token response decides it, and
	 *    anyone else gets one of the isolated renders above.
	 *
	 * No `PUBLIC_APP_DOMAIN` is required: the opaque origin is, for same-origin-policy
	 * purposes, as foreign to the main app as a different domain. The opaque viewer's
	 * API calls are cross-origin and rely on `Access-Control-Allow-Origin: *` + the
	 * bearer token (no cookie); the raw wrapper document always carries `CSP: sandbox`.
	 * Behind a proxy that wants a cookie of its own, they go through this page instead
	 * (embedRelay.ts).
	 */
	import { BROWSER } from 'esm-env'
	import { OpenAPI } from '$lib/gen/core/OpenAPI'
	import { page } from '$app/state'
	import { onDestroy, onMount, setContext, type Snippet } from 'svelte'
	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import { APP_VIEW_PREFIXES, appNavigationTarget } from '$lib/components/apps/appNavigation'
	import { parseHttpUrl } from '$lib/navigationTarget'
	import {
		applyRawAppStorageOp,
		rawAppStorageKey,
		readRawAppStorage
	} from '$lib/components/raw_apps/rawAppStorage'
	import { WINDMILL_RESERVED_QUERY_PARAMS } from '$lib/utils/queryParams'
	import {
		APP_RENDER_VERSION_CONTEXT_KEY,
		APP_TRUSTED_CONTEXT_KEY,
		EMBED_NAV_CONTEXT_KEY,
		type AppRenderVersion,
		type EmbedNav
	} from '../types'
	import { isOpaqueOrigin } from '../markupTrust'
	import { hasStoredAppTrust, storeAppTrust } from '../appTrust'
	import { loadAppPreview } from './loadAppPreview'
	import { dropPrefetched, loadAppCss, onEmbedTheme, type EmbedTokenOpts } from './publicAppApi'
	import { useIsDarkMode } from '$lib/components/DarkModeObserver.svelte'
	import {
		hasStoredSdkConsent,
		sdkConsentCovers,
		storeSdkConsent
	} from '$lib/components/raw_apps/sdkScopes'

	// Everything but a rendered app (sign-in, errors, the SDK consent prompt) loads on
	// demand: a raw app that renders right away needs none of it. See publicAppApi.ts.
	let frameUi:
		| Promise<{
				Alert: typeof import('$lib/components/common/alert/Alert.svelte').default
				Login: typeof import('$lib/components/Login.svelte').default
				RawAppSdkConsent: typeof import('$lib/components/raw_apps/RawAppSdkConsent.svelte').default
				AppTrustPrompt: typeof import('./AppTrustPrompt.svelte').default
				AppRunApprovalPrompt: typeof import('./AppRunApprovalPrompt.svelte').default
		  }>
		| undefined
	function loadFrameUi() {
		return (frameUi ??= Promise.all([
			loadAppCss(),
			import('$lib/components/common/alert/Alert.svelte'),
			import('$lib/components/Login.svelte'),
			import('$lib/components/raw_apps/RawAppSdkConsent.svelte'),
			import('./AppTrustPrompt.svelte'),
			import('./AppRunApprovalPrompt.svelte')
		]).then(([, alert, login, consent, trust, runApproval]) => ({
			Alert: alert.default,
			Login: login.default,
			RawAppSdkConsent: consent.default,
			AppTrustPrompt: trust.default,
			AppRunApprovalPrompt: runApproval.default
		})))
	}

	type EmbedToken = {
		token?: string | null
		raw_app?: boolean
		sandbox?: boolean
		app_path?: string | null
		workspace_id?: string | null
		sdk_scopes?: string[] | null
		viewer_email?: string | null
		moved_to?: string | null
		trust_prompt?: {
			version: number
			deployed_by: string
			deployer_key?: string
			deployed_by_viewer?: boolean
			works_isolated?: boolean
		} | null
		trust_version?: number | null
		run_approval?: {
			version: number
			settings_digest: string
			deployed_by: string
		} | null
	}

	let {
		fetchEmbedToken,
		onViewerReady,
		viewer,
		viewerUrl,
		guestAppPath = undefined,
		guestEntry = 'none',
		onEdit = undefined
	}: {
		/** Embedder-side: validate access + mint the scoped token. Throws with a
		 * `.status` of 401 (login required) or 404 (not found). Pass
		 * `sdkConsent` once the viewer accepted the frontend-SDK permission
		 * banner — only then does the backend mint the raw-app SDK token. */
		fetchEmbedToken: (opts?: EmbedTokenOpts) => Promise<EmbedToken>
		/** Viewer-side: fired (once per received token) when the embed token is
		 * available, before the app renders. Use it to kick off data loading.
		 * `requestTokenRefresh` asks the embedder for a fresh token on a 401. */
		onViewerReady?: (token: string | undefined, requestTokenRefresh: () => void) => void
		/** Viewer-side: renders the actual app once the embed token is available. */
		viewer: Snippet
		/** Embedder-side: override the opaque iframe src (the route that renders the
		 * viewer). Defaults to the current route + `wm_embed=1` (public routes embed
		 * themselves). The in-workspace viewer sets this because its embedder route
		 * (`/apps/get`, auth-gated, with chrome) differs from the cookieless,
		 * chrome-less viewer route (`/app_embed`). */
		viewerUrl?: string
		/** `<workspace>/<app_path>` when this app is open to guests. The embedder's
		 * login gate fires before the page's own load, so the page must resolve this
		 * up front and pass it down — otherwise a signed-out visitor is offered an
		 * ordinary sign-in that creates an account and still cannot open the app. */
		guestAppPath?: string | undefined
		/** Whether the app admits guests, as far as the page has found out. The sign-in
		 * card waits while `pending` (a configured auto-login would otherwise start an
		 * ordinary sign-in) and refuses to offer one on `error` — a transient fault must
		 * not become an account and a seat. Nothing else waits on it. */
		guestEntry?: 'pending' | 'none' | 'guest' | 'error'
		/** Set when the viewer can edit the app: the trust prompt then points at its settings. */
		onEdit?: () => void
	} = $props()

	const EMBED_PARAM = 'wm_embed'
	const ORIGIN_PARAM = 'wm_embedder_origin'
	const MOVED_PARAM = 'wm_moved'

	const framed = BROWSER && window.parent !== window
	// The viewer is only ever the embedder's sandboxed iframe; anywhere else the page
	// renders as an embedder, as it does without `wm_embed`.
	const isViewer =
		BROWSER && page.url.searchParams.get(EMBED_PARAM) === '1' && framed && isOpaqueOrigin()

	// ----------------------------- viewer mode -----------------------------
	let viewerToken: string | undefined = $state(undefined)
	let viewerReady = $state(false)
	// Set when viewer mode never receives a token (see the orphan timer in onMount):
	// the page carries `wm_embed` but isn't actually framed by a Windmill embedder.
	let viewerOrphaned = $state(false)
	const expectedEmbedderOrigin = BROWSER ? page.url.searchParams.get(ORIGIN_PARAM) : null

	/** The URL an embed redirected from the app's old address should use instead. */
	const movedEmbedUrl = (() => {
		if (!BROWSER || !framed || page.url.searchParams.get(MOVED_PARAM) !== '1') return undefined
		const url = new URL(page.url)
		url.searchParams.delete(MOVED_PARAM)
		return url.toString()
	})()
	let movedEmbedDismissed = $state(false)

	// Components that embed the token in a URL (images, PDFs, downloads, SSE) read
	// it from the `AuthToken` context. In viewer mode that must be the embed token;
	// the getter keeps it in sync once the token arrives. In direct render
	// (unsandboxed / raw — the viewer snippet runs on this page, not in the opaque
	// iframe) expose the page's own bearer credential when there is one: JWT public
	// URLs put it in `OpenAPI.TOKEN` (set before the app loads) and have no cookie
	// to fall back on. Cookie sessions have no bearer here and keep using the cookie.
	setContext<{ token?: string }>('AuthToken', {
		get token() {
			if (isViewer) return viewerToken
			return typeof OpenAPI.TOKEN === 'string' && OpenAPI.TOKEN ? OpenAPI.TOKEN : undefined
		}
	})

	function handleViewerMessage(e: MessageEvent) {
		// The embedder has a real origin, so we can validate both the source and
		// the origin of messages we receive.
		if (e.source !== window.parent) return
		if (expectedEmbedderOrigin && e.origin !== expectedEmbedderOrigin) return
		if (e.data?.type === 'wm_embed_token') {
			const token = e.data.token ?? undefined
			viewerToken = token
			// The bearer token (when present) is the credential the app uses; no
			// cookie reaches this opaque origin.
			OpenAPI.TOKEN = token
			viewerReady = true
			viewerOrphaned = false
			onViewerReady?.(token, requestTokenRefresh)
		} else if (e.data?.type === 'wm_embed_theme') {
			onEmbedTheme(e.data.dark === true)
		}
	}

	/** Passed to the viewer: when the rendered app gets a 401 (e.g. the embed
	 * token expired) it calls this to ask the embedder for a fresh token. */
	function requestTokenRefresh() {
		if (!isViewer) {
			// Embedder-side direct render (raw app, or unsandboxed app): there is no
			// opaque viewer to message — just re-run the access check / app load.
			initEmbedder()
			return
		}
		viewerReady = false
		window.parent.postMessage({ type: 'wm_embed_unauthorized' }, expectedEmbedderOrigin ?? '*')
	}

	// WIN-2006: the app runs inside the (opaque) viewer iframe, so its in-app URL
	// changes never reach the top address bar — breaking shareable deep links. Relay
	// the hash + query up to the embedder, which mirrors them onto its own URL
	// (e.g. the navbar component's same-app links set ?query and #hash). Never the
	// path: the embedder keeps its own pathname, so a hostile app can't rewrite the
	// address bar to an unrelated route. Transport params (wm_embed, …) are
	// stripped before relaying.
	let origPushState: typeof history.pushState | undefined
	let origReplaceState: typeof history.replaceState | undefined
	function relayHash() {
		try {
			const params = new URLSearchParams(window.location.search)
			const reserved: string[] = []
			params.forEach((_v, k) => {
				if (WINDMILL_RESERVED_QUERY_PARAMS.has(k)) reserved.push(k)
			})
			reserved.forEach((k) => params.delete(k))
			const qs = params.toString()
			const search = qs ? `?${qs}` : ''
			window.parent.postMessage(
				{ type: 'wm_embed_hash', hash: window.location.hash, search },
				expectedEmbedderOrigin ?? '*'
			)
		} catch (_) {}
	}

	// Top-level navigation relay (WIN-2006): in-app links to other apps (navbar
	// "app" items) must navigate the top page — navigating inside the opaque
	// iframe would load the SPA cookieless. Consumed by PublicApp via gotoFn.
	function navigateTop(href: string) {
		try {
			window.parent.postMessage({ type: 'wm_embed_navigate', href }, expectedEmbedderOrigin ?? '*')
		} catch (_) {}
	}
	setContext<EmbedNav | undefined>(EMBED_NAV_CONTEXT_KEY, isViewer ? { navigateTop } : undefined)

	// Plain links (markdown, HTML components) would otherwise load inside the
	// cookieless frame, or put an external site in it. Bound on <body> so the link's own
	// handlers run first and can cancel it, and before SvelteKit's router on <html>,
	// which skips a prevented click. A link to this same page only changes ?query/#hash,
	// which the hash relay mirrors, so it stays in the frame.
	function relayLinkClick(e: MouseEvent) {
		if (e.defaultPrevented || e.button !== 0 || e.metaKey || e.ctrlKey || e.shiftKey || e.altKey)
			return
		// Attributes, not properties: on an SVG <a> those are SVGAnimatedString.
		const a = (e.target as Element | null)?.closest?.('a[href]')
		const target = a?.getAttribute('target')
		if (
			!a ||
			a.hasAttribute('download') ||
			(target && !['_self', '_top', '_parent'].includes(target))
		)
			return
		const url = new URL(a.getAttribute('href')!, document.baseURI)
		// The embedder only relays http(s); mailto:, tel: and the like work in the frame.
		if (url.protocol !== 'http:' && url.protocol !== 'https:') return
		const sameOrigin = url.origin === window.location.origin
		if (sameOrigin && url.pathname === window.location.pathname) return
		e.preventDefault()
		navigateTop(sameOrigin ? url.pathname + url.search + url.hash : url.href)
	}
	function installHashRelay() {
		origPushState = history.pushState
		origReplaceState = history.replaceState
		history.pushState = function (data, unused, url) {
			origPushState?.call(history, data, unused, url ?? null)
			relayHash()
		}
		history.replaceState = function (data, unused, url) {
			origReplaceState?.call(history, data, unused, url ?? null)
			relayHash()
		}
		window.addEventListener('hashchange', relayHash)
		window.addEventListener('popstate', relayHash)
	}
	function uninstallHashRelay() {
		if (origPushState) history.pushState = origPushState
		if (origReplaceState) history.replaceState = origReplaceState
		window.removeEventListener('hashchange', relayHash)
		window.removeEventListener('popstate', relayHash)
	}

	// ---------------------------- embedder mode ----------------------------
	type FrameStatus =
		| 'loading'
		| 'ready'
		| 'noPermission'
		| 'notExists'
		| 'sdkPrompt'
		| 'trustPrompt'
		| 'runApproval'
		| 'leftUnrun'
		| 'moved'
	let status = $state<FrameStatus>('loading')
	/** Whether the visitor holds an account session, probed whenever the app denies
	 * them. An account this app still refuses is not something signing in again can
	 * fix — an identity with an account is never given a guest session — so the card
	 * gives way to an explanation. */
	let accountSession = $state<'unknown' | 'none' | 'held'>('unknown')
	/** What the sign-in refused with, shown above the card until the next attempt. */
	let signInError: string | undefined = $state(undefined)
	let deniedStatus: number | undefined = $state(undefined)
	/** The sign-in card belongs on a 401, and on a 403 unless discovery has settled
	 * that the app is not open to guests: a 403 on a guest app is a session for another
	 * app of the workspace, which a fresh sign-in replaces. True while discovery is
	 * pending, so the skeleton shows rather than a flash of "Not found". */
	let offerSignIn = $derived(
		status === 'noPermission' ||
			(status === 'notExists' && deniedStatus === 403 && guestEntry !== 'none')
	)
	let signInDidNotHelp = $derived(offerSignIn && accountSession === 'held')
	$effect(() => {
		if (offerSignIn && accountSession === 'unknown') {
			// Workspace-less, so it answers for an account and never for a guest
			// (pinned to its workspace) or for nobody.
			import('$lib/gen')
				.then(({ UserService }) => UserService.getCurrentEmail())
				.then(() => (accountSession = 'held'))
				.catch(() => (accountSession = 'none'))
		}
	})

	// The stale guest session must be gone before the card mounts: it still
	// authenticates here, so the popup's success poll would see it and complete the
	// sign-in before the new session lands. The card waits on `staleGuestCleared`; a
	// failed logout fails closed rather than offering a sign-in that cannot complete.
	let staleGuestCleared = $state(false)
	let staleGuestLogoutFailed = $state(false)
	$effect(() => {
		if (deniedStatus === 403 && guestEntry === 'guest' && !staleGuestCleared) {
			import('$lib/gen')
				.then(({ UserService }) => UserService.logout())
				.then(() => {
					dropPrefetched()
					staleGuestCleared = true
				})
				.catch(() => (staleGuestLogoutFailed = true))
		}
	})
	let embedToken: string | null = $state(null)
	let iframeEl: HTMLIFrameElement | undefined = $state(undefined)

	// Raw-app frontend SDK (viewer-permissioned windmill-client): the scopes the
	// app policy declares, and the viewer-identity token minted after consent.
	// RawAppPreview reads the token via context and exposes it to the bundle as
	// `window.process.env` so a bundled `windmill-client` auto-configures.
	let sdkScopes: string[] | undefined = $state(undefined)
	let sdkToken: string | undefined = $state(undefined)
	// The viewer's own email (from the embed-token response), used to key the
	// stored "do not ask again" per person on this shared browser origin.
	let viewerEmail = $state('')
	// Set once the viewer declined, or a mint failed for a reason other than lost
	// access: from then on the app renders credential-less without asking again.
	let sdkTokenless = false
	// See `mintWithConsent`: every render-mode change restarts initialization, but
	// a bounded number of times so an app being redeployed continuously can't spin
	// the viewer.
	let modeChangeRestarts = 0
	const MAX_MODE_CHANGE_RESTARTS = 3

	// Trust prompt: shown before an app runs with the viewer's session, when someone else
	// deployed its live version and its code may need the page's origin; an app that shows no
	// such need opens isolated without asking. "Continue" is remembered per deployer; "Open
	// isolated" is not, so reloading asks again and is the way back to the unsandboxed render.
	let trustPrompt: NonNullable<EmbedToken['trust_prompt']> | undefined = $state(undefined)
	// `<viewer email>:<version>`: a sign-in as someone else through this frame must not
	// inherit the previous viewer's answer.
	let trusted: string | undefined = $state(undefined)
	let isolated = false
	// The prompt skipped because the app's code showed no use of the page: it opened isolated,
	// and the viewer can still ask for it with their access.
	let autoIsolated: NonNullable<EmbedToken['trust_prompt']> | undefined = $state(undefined)
	let askInsteadOfIsolating = false
	function hasStoredTrust(prompt: NonNullable<EmbedToken['trust_prompt']>): boolean {
		return hasStoredAppTrust(viewerEmail, workspaceId ?? '', appPath ?? '', prompt)
	}
	setContext(APP_TRUSTED_CONTEXT_KEY, {
		get value() {
			return trusted !== undefined
		}
	})
	// The version the answer above is about; the page loads the app apart, possibly after a
	// redeploy. Bounded so a page that keeps loading another version stops asking.
	let trustVersion: number | undefined = $state(undefined)
	let versionRechecks = 0
	const MAX_VERSION_RECHECKS = 3
	// The loaded version last asked about: the value on screen until the reload lands is still
	// that one, and must not ask again.
	let recheckedFor: number | undefined = undefined
	setContext<AppRenderVersion>(APP_RENDER_VERSION_CONTEXT_KEY, {
		get version() {
			return trustVersion
		},
		recheck(loadedVersion) {
			if (loadedVersion === recheckedFor) return
			recheckedFor = loadedVersion
			if (versionRechecks++ < MAX_VERSION_RECHECKS) {
				initEmbedder()
			} else {
				status = 'notExists'
			}
		}
	})

	// Run approval: the app's runnables run as the viewer (Viewer mode, or a raw app's SDK token),
	// and the viewer has yet to approve its live version. The server refuses those runs until
	// then; this asks once per version, before anything renders, and covers the trust prompt too
	// when both apply.
	let runApproval: NonNullable<EmbedToken['run_approval']> | undefined = $state(undefined)
	let runApprovalCoversTrust = $state(false)

	// Whether the server says this viewer gets the isolated render (the publisher
	// opted in, or the viewer is not a member of the app's workspace). Read only from
	// the embed-token response, and a response without it counts as isolated: the
	// app's own policy must never decide this on the client.
	let sandboxed = $state(true)

	// WIN-2006 Variant A: raw apps render single-iframe. The author's bundle is
	// already isolated in its own opaque iframe (served + CSP-sandboxed by the
	// backend), so the viewer skips the opaque-viewer indirection and the embed
	// token entirely — it renders the app directly on this (real) origin and the
	// bridge calls the backend with the page credential (cookie / JWT / anonymous),
	// matching the logged-in raw viewer. Low-code keeps the opaque viewer + token.
	let isRaw = $state(false)

	// WIN-2006: the resolved app path + workspace, used together to scope this app's
	// backing localStorage (below) so sandboxed apps don't share one store (even two
	// apps at the same path in different workspaces).
	let appPath: string | undefined = $state(undefined)
	let workspaceId: string | undefined = $state(undefined)

	// Same-origin (full session) execution: every app that wasn't opted into
	// sandbox isolation. RawAppPreview reads this to drop the bundle's opaque
	// sandbox; an unsandboxed low-code app renders directly here.
	let unsandboxed = $derived(!sandboxed)

	// Read by RawAppPreview (and any app component) to render same-origin (full
	// access) instead of the sandboxed bundle iframe.
	setContext('IS_APP_UNSANDBOXED', {
		get value() {
			return unsandboxed
		}
	})

	// Read by RawAppPreview: the consented viewer-scoped SDK token to expose to
	// the bundle, sandboxed or not.
	setContext('RAW_APP_SDK_TOKEN', {
		get value() {
			return sdkToken
		}
	})

	function buildViewerUrl(): string {
		// Default: embed the current route. The in-workspace viewer overrides this
		// with a dedicated cookieless, chrome-less viewer route (`/app_embed`).
		const url = new URL(viewerUrl ?? window.location.href, window.location.origin)
		url.searchParams.set(EMBED_PARAM, '1')
		url.searchParams.set(ORIGIN_PARAM, window.location.origin)
		// Same origin (no separate domain); the sandbox makes it opaque.
		return url.pathname + url.search + url.hash
	}

	async function initEmbedder() {
		status = 'loading'
		try {
			const resp = await fetchEmbedToken({ isolate: isolated })
			if (resp.moved_to) {
				// An embed follows to the same page, query and hash included, so `wm_coep` and the
				// app's own state come along. A visit gets no link, so that nothing on the main host
				// leads to author-written content.
				if (framed) {
					const url = new URL(window.location.href)
					url.hostname = resp.moved_to
					url.searchParams.set(MOVED_PARAM, '1')
					window.location.replace(url)
				} else status = 'moved'
				return
			}
			embedToken = resp.token ?? null
			sandboxed = resp.sandbox !== false
			isRaw = resp.raw_app ?? false
			appPath = resp.app_path ?? undefined
			workspaceId = resp.workspace_id ?? undefined
			// The backend only advertises scopes where a token could actually be
			// minted (a raw app, viewer authenticated), and mints one only on the
			// follow-up request carrying the viewer's consent.
			sdkScopes = resp.sdk_scopes?.length ? resp.sdk_scopes : undefined
			viewerEmail = resp.viewer_email ?? ''
			sdkToken = undefined
			trustPrompt = resp.trust_prompt ?? undefined
			trustVersion = resp.trust_version ?? undefined
			const answer = trustPrompt ? `${viewerEmail}:${trustPrompt.version}` : undefined
			runApproval = resp.run_approval ?? undefined
			if (runApproval) {
				runApprovalCoversTrust =
					!!trustPrompt &&
					!trustPrompt.works_isolated &&
					trusted !== answer &&
					!hasStoredTrust(trustPrompt)
				status = 'runApproval'
				return
			}
			if (trustPrompt && trusted !== answer && !hasStoredTrust(trustPrompt)) {
				trusted = undefined
				if (trustPrompt.works_isolated && !isolated && !askInsteadOfIsolating) {
					autoIsolated = trustPrompt
					isolated = true
					return initEmbedder()
				}
				status = 'trustPrompt'
				return
			}
			trusted = answer
			if (sdkScopes && !sdkTokenless) {
				if (!hasStoredSdkConsent(viewerEmail, workspaceId ?? '', appPath ?? '', sdkScopes)) {
					// Ask before the app's code runs: the token is the bundle's only
					// direct API access, so the answer decides that whole surface.
					status = 'sdkPrompt'
					return
				}
				await mintWithConsent()
				return
			}
			finishReady()
		} catch (e: any) {
			// 401: no session. 403 on an app that admits guests: a guest session for a
			// different app of this workspace, which a fresh sign-in replaces. Either
			// way the sign-in card is the answer; anything else is not found.
			deniedStatus = e?.status
			status = e?.status === 401 ? 'noPermission' : 'notExists'
		}
	}

	/** Re-request the token with consent. The token is optional (see "Open without
	 * granting"), so any failure other than lost access still renders the app
	 * credential-less — a scope-restricted viewer (external-JWT share link) would
	 * otherwise never see it. Returns whether a token was obtained. */
	async function mintWithConsent(): Promise<boolean> {
		const approved = sdkScopes ?? []
		const wasRaw = isRaw
		const wasSandboxed = sandboxed
		try {
			const resp = await fetchEmbedToken({ sdkConsent: true, isolate: isolated })
			// A redeploy during the prompt changes what `token` means (SDK token when
			// raw, embed token when sandboxed low-code), so rendering from the first
			// response's mode would bypass new isolation or leave the viewer
			// unauthenticated. Start over; bounded so redeploys can't bounce forever.
			const modeChanged =
				(resp.raw_app ?? false) !== wasRaw || (resp.sandbox !== false) !== wasSandboxed
			if (modeChanged) {
				if (modeChangeRestarts < MAX_MODE_CHANGE_RESTARTS) {
					modeChangeRestarts++
					await initEmbedder()
					return false
				}
				// Out of restarts: render nothing rather than route a token meant for
				// another mode (a low-code embed token into `sdkToken`, say).
				status = 'notExists'
				return false
			}
			sandboxed = resp.sandbox !== false
			isRaw = resp.raw_app ?? false
			appPath = resp.app_path ?? appPath
			workspaceId = resp.workspace_id ?? workspaceId
			const granted = resp.sdk_scopes ?? []
			if (!sdkConsentCovers(approved, granted)) {
				// The app was redeployed with more scopes between the prompt and the
				// mint. Never inject a token carrying scopes the viewer wasn't shown:
				// drop it and ask again with the new set.
				sdkScopes = granted
				sdkToken = undefined
				status = 'sdkPrompt'
				return false
			}
			if (resp.run_approval) {
				// Deployed again since the prompt: the new version is approved first.
				runApproval = resp.run_approval
				runApprovalCoversTrust = false
				sdkToken = undefined
				status = 'runApproval'
				return false
			}
			sdkToken = resp.token ?? undefined
			// The version the token was minted for: the page renders that one only.
			trustVersion = resp.trust_version ?? trustVersion
		} catch (e: any) {
			if (e?.status === 401) {
				status = 'noPermission'
				return false
			}
			console.warn('Failed to mint the raw app frontend SDK token', e)
			// The failed request left us no fresh view of how the app must render, and
			// the first response's mode may already be stale (a redeploy can have
			// enabled sandbox isolation while the prompt was open). Re-init for current
			// metadata; `sdkTokenless` stops that pass from retrying the mint.
			sdkToken = undefined
			sdkTokenless = true
			await initEmbedder()
			return false
		}
		finishReady()
		return sdkToken !== undefined
	}

	function finishReady() {
		status = 'ready'
		if (unsandboxed || isRaw) {
			// Render the app directly on this origin: same-origin when unsandboxed
			// (the default), or a single opaque bundle iframe when it's a sandboxed
			// raw app. A low-code app's runtime downloads alongside the app payload.
			if (!isRaw) {
				loadAppCss().catch(() => {})
				loadAppPreview().catch(() => {})
			}
			onViewerReady?.(undefined, requestTokenRefresh)
		} else {
			// Sandboxed low-code: hand the scoped token to the opaque viewer iframe.
			postTokenToIframe()
		}
	}

	async function onSdkConsentContinue(dontAskAgain: boolean) {
		status = 'loading'
		const minted = await mintWithConsent()
		// Only remember the choice once it actually produced a token, so a viewer
		// whose mint fails keeps being asked instead of silently never getting one.
		if (dontAskAgain && minted) {
			storeSdkConsent(viewerEmail, workspaceId ?? '', appPath ?? '', sdkScopes ?? [])
		}
	}

	/** Declined: render credential-less, never stored. Re-init first — a redeploy
	 * during the prompt can have enabled sandboxing, and the pre-prompt mode would
	 * put that bundle on the same-origin path. */
	function onSdkConsentDecline() {
		sdkToken = undefined
		sdkTokenless = true
		initEmbedder()
	}

	/** Re-init rather than render from the prompted response: a redeploy while the prompt
	 * was open must be asked about again. */
	function onTrustContinue() {
		if (!trustPrompt) return
		trusted = `${viewerEmail}:${trustPrompt.version}`
		storeAppTrust(viewerEmail, workspaceId ?? '', appPath ?? '', trustPrompt)
		isolated = false
		autoIsolated = undefined
		initEmbedder()
	}

	/** The one answer covers the trust prompt and the SDK consent it showed, when they apply. */
	function onRunApproved(approvedSdkScopes: string[]) {
		if (runApprovalCoversTrust && trustPrompt) {
			trusted = `${viewerEmail}:${trustPrompt.version}`
			storeAppTrust(viewerEmail, workspaceId ?? '', appPath ?? '', trustPrompt)
		}
		if (approvedSdkScopes.length > 0) {
			storeSdkConsent(viewerEmail, workspaceId ?? '', appPath ?? '', approvedSdkScopes)
		}
		runApproval = undefined
		initEmbedder()
	}

	function onRunApprovalLeave() {
		status = 'leftUnrun'
	}

	function onTrustIsolate() {
		isolated = true
		initEmbedder()
	}

	/** Asked from a fresh response, not the one the app opened isolated on: that one carries no
	 * viewer email to remember the answer under, and may be about an older version. */
	function openWithAccess() {
		askInsteadOfIsolating = true
		isolated = false
		autoIsolated = undefined
		initEmbedder()
	}

	function postTokenToIframe() {
		// The iframe is an opaque origin ("null"), which cannot be named as a
		// targetOrigin, so we use '*'. This only relaxes the receiver-origin
		// check; the message is still delivered solely to our own iframe's
		// contentWindow, whose content we control.
		iframeEl?.contentWindow?.postMessage({ type: 'wm_embed_token', token: embedToken }, '*')
	}

	// The opaque frame cannot read the viewer's Windmill theme. It asks for its storage from
	// app.html's first script, so answering there gets the theme in before the app renders.
	function postThemeToIframe() {
		const dark = document.documentElement.classList.contains('dark')
		iframeEl?.contentWindow?.postMessage({ type: 'wm_embed_theme', dark }, '*')
	}
	useIsDarkMode({ onChange: postThemeToIframe })

	// Persistence authority (WIN-2006): opaque app frames (the viewer SPA) have no
	// real Web Storage, so the embedder — on the real origin — backs their
	// `localStorage` here. The store is scoped PER APP (keyed by workspace + app path)
	// so one sandboxed app cannot read or clobber another's storage. Updated with
	// per-key ops so concurrent frames of the same app merge instead of clobbering.
	function lsKey(): string {
		return rawAppStorageKey(workspaceId ?? '', appPath ?? '')
	}
	function readSharedLs(): Record<string, string> {
		return readRawAppStorage(lsKey())
	}

	// Loaded on demand: only a viewer behind a proxy that refuses its own requests asks.
	let stopRelay: (() => void) | undefined
	async function serveRelay(port: MessagePort | undefined) {
		if (!port) return
		const { serveEmbedRelay } = await import('./embedRelay')
		stopRelay?.()
		stopRelay = serveEmbedRelay(port, { token: () => embedToken, workspace: () => workspaceId })
	}

	function handleEmbedderMessage(e: MessageEvent) {
		// The viewer is opaque-origin (e.origin === 'null'), so we authenticate
		// the message by source identity only. Storage messages come from the opaque
		// low-code viewer SPA's shim and are backed in this app's per-app store.
		if (e.source !== iframeEl?.contentWindow) return
		if (e.data?.type === 'wm_embed_ready') {
			postTokenToIframe()
		} else if (e.data?.type === 'wm_embed_unauthorized') {
			initEmbedder()
		} else if (e.data?.type === 'wm_embed_relay') {
			serveRelay(e.ports[0])
		} else if (e.data?.type === 'wm_ls_req') {
			postThemeToIframe()
			iframeEl?.contentWindow?.postMessage({ type: 'wm_ls_hydrate', data: readSharedLs() }, '*')
		} else if (e.data?.type === 'wm_ls_op') {
			applyRawAppStorageOp(lsKey(), e.data)
		} else if (e.data?.type === 'wm_embed_hash') {
			// Mirror the viewer's in-app hash + query onto our own URL (shareable
			// deep links). Keep our pathname (an app can't rewrite the address bar
			// to another route) and our own transport params (e.g. wm_coep).
			const hash = typeof e.data.hash === 'string' ? e.data.hash : ''
			const relayed = new URLSearchParams(
				typeof e.data.search === 'string' ? e.data.search : window.location.search
			)
			for (const k of WINDMILL_RESERVED_QUERY_PARAMS) {
				relayed.delete(k)
				const own = new URLSearchParams(window.location.search).get(k)
				if (own !== null) relayed.set(k, own)
			}
			const qs = relayed.toString()
			const search = qs ? `?${qs}` : ''
			if (window.location.hash !== hash || window.location.search !== search) {
				history.replaceState(null, '', window.location.pathname + search + hash)
			}
		} else if (e.data?.type === 'wm_embed_navigate') {
			// App-initiated same-window navigation (navbar app items, frontend-script
			// `goto`, button `gotoUrl`, plain links), honoured only on a user activation.
			// Within this instance it goes only to another app's view: any other page here
			// (an editor, settings, OAuth) would run with the viewer's session on a request
			// the app's code made. Other http(s) sites load in place.
			const href = typeof e.data.href === 'string' ? e.data.href : ''
			// Sticky, not transient, activation: a button's `gotoUrl` runs once its job is done,
			// often after the few seconds a transient activation lasts.
			if (navigator.userActivation && !navigator.userActivation.hasBeenActive) {
				console.warn(
					`This app asked to navigate to ${href.slice(0, 200)} before any click; it was not followed. ` +
						'An app navigates this page only once the user has interacted with it.'
				)
				return
			}
			const target = appNavigationTarget(href, window.location.origin)
			if (target) {
				// A page load, never client-side routing: the server decides which pages each host
				// serves (the public app domain refuses the product's own), and routing from one app
				// page to another keeps the first app mounted.
				window.location.href = target.href
			} else {
				console.warn(
					`This app asked to navigate to ${href.slice(0, 200)}; it was not followed. In this page an ` +
						`app navigates only to app views (${APP_VIEW_PREFIXES.join(', ')}) and http(s) URLs. ` +
						'Open other pages in a new tab, with a link whose target is "_blank".'
				)
				void offerNewTab(href)
			}
		}
	}

	// A page of this instance the app asked for that it may not open in place: the viewer is told,
	// and opens it in a new tab with one click if they want it. One notice at a time.
	let newTabNotice: { destroy: () => void } | undefined
	async function offerNewTab(href: string) {
		let url: URL | undefined
		try {
			url = parseHttpUrl(new URL(href, window.location.origin).href)
		} catch {}
		if (!url || url.origin !== window.location.origin) return
		const shown = (url.pathname + url.search).slice(0, 120)
		// Loaded on demand: `$lib/toast` reaches melt-ui, which a public app page must not
		// load statically (see publicAppApi.ts).
		const { sendUserToast } = await import('$lib/toast')
		newTabNotice?.destroy()
		newTabNotice = sendUserToast(
			`This app wanted to open ${shown} here. Apps open only other apps in place.`,
			'info',
			[
				{
					label: 'Open in a new tab',
					callback: () => window.open(url!.href, '_blank', 'noopener')
				}
			],
			undefined,
			10000
		)
	}

	onMount(() => {
		if (isViewer) {
			// Only a sandboxed low-code app is ever framed as a viewer.
			loadAppCss().catch(() => {})
			loadAppPreview().catch(() => {})
			window.addEventListener('message', handleViewerMessage)
			installHashRelay()
			document.body.addEventListener('click', relayLinkClick)
			// Announce readiness so the embedder sends us the token.
			window.parent.postMessage({ type: 'wm_embed_ready' }, expectedEmbedderOrigin ?? '*')
			// This page is only ever loaded as the embedder's opaque iframe, which
			// replies with the token within milliseconds. If none arrives, it was
			// opened with `wm_embed` outside a Windmill embedder (e.g. its iframe src
			// embedded directly in a third-party page); show a diagnostic instead of an
			// indefinite skeleton.
			const orphanTimer = setTimeout(() => {
				if (!viewerReady) viewerOrphaned = true
			}, 3000)
			return () => clearTimeout(orphanTimer)
		} else {
			window.addEventListener('message', handleEmbedderMessage)
			initEmbedder()
		}
	})

	onDestroy(() => {
		if (!BROWSER) return
		window.removeEventListener('message', handleViewerMessage)
		window.removeEventListener('message', handleEmbedderMessage)
		stopRelay?.()
		if (isViewer) {
			uninstallHashRelay()
			document.body.removeEventListener('click', relayLinkClick)
		}
	})
</script>

{#if isViewer}
	{#if viewerReady}
		{@render viewer()}
	{:else if viewerOrphaned}
		{#await loadFrameUi() then { Alert }}
			<div class="px-4 mt-20 max-w-xl mx-auto">
				<Alert type="info" title="Open this app from Windmill">
					This is a Windmill app viewer and must be loaded by Windmill. If you embedded it in your
					own page, use the app's public URL without the <code>wm_embed</code> parameter.
				</Alert>
			</div>
		{/await}
	{:else}
		{#await loadAppCss() then}
			<Skeleton layout={[[4], 0.5, [50]]} />
		{/await}
	{/if}
{:else if status === 'loading'}
	{#await loadAppCss() then}
		<Skeleton layout={[[4], 0.5, [50]]} />
	{/await}
{:else if status === 'ready'}
	{#if unsandboxed}
		<!-- Same-origin (full session): the app was not opted into sandbox isolation
		     (the default). Rendered directly here; RawAppPreview reads
		     IS_APP_UNSANDBOXED to drop the bundle's opaque sandbox. -->
		{@render viewer()}
	{:else if isRaw}
		<!-- Variant A: sandboxed raw app rendered directly on the real origin. The
		     untrusted author bundle stays isolated in its own opaque iframe (inside
		     RawAppPreview); no opaque viewer and no embed token are needed. -->
		{@render viewer()}
	{:else}
		<!-- referrerpolicy: the embedder page URL can carry a viewer credential (the
		     JWT path segment of share links); without this, the same-origin iframe
		     navigation would expose it to app-authored code via document.referrer.
		     Styled inline: it can render before app.css has loaded. -->
		<iframe
			bind:this={iframeEl}
			src={buildViewerUrl()}
			title="App"
			style="display: block; width: 100%; height: 100%; border: 0"
			sandbox="allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals"
			allow="clipboard-read; clipboard-write; fullscreen"
			referrerpolicy="no-referrer"
		></iframe>
	{/if}
	{#if autoIsolated && !framed}
		{#await import('./AutoIsolatedAction.svelte') then { default: AutoIsolatedAction }}
			<AutoIsolatedAction deployedBy={autoIsolated.deployed_by} onOpen={openWithAccess} />
		{/await}
	{/if}
	{#if movedEmbedUrl && !movedEmbedDismissed}
		{#await loadFrameUi() then { Alert }}
			<div
				class="fixed bottom-3 left-3 right-3 z-50 max-w-xl mx-auto shadow-md rounded-md bg-surface"
			>
				<Alert
					type="warning"
					title="This embed uses an old address"
					actions={[{ label: 'Dismiss', onClick: () => (movedEmbedDismissed = true) }]}
				>
					It will stop working soon. If you manage this page, change the embed's address to <code
						class="break-all select-all">{movedEmbedUrl}</code
					>
				</Alert>
			</div>
		{/await}
	{/if}
{:else}
	{#await loadFrameUi() then { Alert, Login, RawAppSdkConsent, AppTrustPrompt, AppRunApprovalPrompt }}
		{#if status === 'moved'}
			<div class="px-4 mt-20 max-w-xl mx-auto">
				<Alert type="info" title="This app has moved">
					This link no longer works. Ask the person who shared it with you for the new one. If you
					own this app, open it in Windmill to copy its new link.
				</Alert>
			</div>
		{:else if status === 'notExists' && !offerSignIn}
			<div class="px-4 mt-20">
				<Alert type="error" title="Not found">
					There was an error loading the app, is the url correct?
					<a href="/">Go to Windmill</a>
				</Alert>
			</div>
		{:else if status === 'runApproval' && runApproval}
			<AppRunApprovalPrompt
				workspace={workspaceId ?? ''}
				path={appPath ?? ''}
				deployedBy={runApproval.deployed_by}
				alsoRendersWithSession={runApprovalCoversTrust}
				onApproved={onRunApproved}
				onLeave={onRunApprovalLeave}
			/>
		{:else if status === 'leftUnrun'}
			<div class="px-4 mt-20 max-w-xl mx-auto">
				<Alert
					type="info"
					title="This app was not run"
					actions={[{ label: 'Review it again', onClick: () => initEmbedder() }]}
				>
					Nothing in it ran as you.
				</Alert>
			</div>
		{:else if status === 'trustPrompt' && trustPrompt}
			<AppTrustPrompt
				deployedBy={trustPrompt.deployed_by}
				deployedByViewer={trustPrompt.deployed_by_viewer}
				{onEdit}
				onContinue={onTrustContinue}
				onIsolate={onTrustIsolate}
			/>
		{:else if status === 'sdkPrompt'}
			<!-- Raw-app frontend SDK: ask before the app's code runs, so the viewer sees
	     what it will be able to do with their identity. -->
			<RawAppSdkConsent
				scopes={sdkScopes ?? []}
				onContinue={onSdkConsentContinue}
				onDecline={onSdkConsentDecline}
			/>
		{:else if offerSignIn && (guestEntry === 'pending' || accountSession === 'unknown' || (deniedStatus === 403 && guestEntry === 'guest' && !staleGuestCleared && !staleGuestLogoutFailed))}
			<Skeleton layout={[[4], 0.5, [50]]} />
		{:else if offerSignIn && (guestEntry === 'error' || staleGuestLogoutFailed)}
			<div class="px-4 mt-20">
				<Alert type="error" title="Could not check access">
					The app could not be reached to find out who may open it. Reload to try again.
				</Alert>
			</div>
		{:else if offerSignIn}
			<!-- Login happens here, on the embedder (main) window, so the session cookie
	     is set on the main origin only and never reaches the opaque iframe. -->
			{#if signInDidNotHelp}
				<!-- Offering the same sign-in again would loop: they are signed in, and this
		     app still will not open for them. Say why and stop. -->
				<div class="px-4 mt-20 w-full text-center font-bold text-xl">
					You are signed in, but this app is not open to you
				</div>
				<div class="text-center mt-8 text-sm text-primary">
					It is open to the people it was shared with{guestAppPath
						? ', and to guests who have no Windmill account'
						: ''}. Ask the person who shared it to give your account access.
				</div>
			{:else}
				{#if guestAppPath}
					<div class="px-4 mt-20 w-full text-center font-bold text-xl">Sign in to open this app</div
					>
					<div class="text-center mt-8 text-sm text-primary">
						You do not need a Windmill account. Signing in lets you open this app and nothing else.
					</div>
				{:else}
					<div class="px-4 mt-20 w-full text-center font-bold text-xl">
						This app requires read access
					</div>
				{/if}
				{#if signInError}
					<div class="px-2 mx-auto mt-8 max-w-xl w-full">
						<Alert type="error" title="Could not sign you in">{signInError}</Alert>
					</div>
				{/if}
				<div class="px-2 mx-auto mt-20 max-w-xl w-full">
					<Login
						onLoginSuccess={() => {
							dropPrefetched()
							signInError = undefined
							accountSession = 'unknown'
							initEmbedder()
						}}
						onLoginError={(message) => (signInError = message)}
						popup
						guestApp={guestAppPath}
						rd={page.url.pathname + page.url.search + page.url.hash}
					/>
				</div>
			{/if}
		{/if}
	{/await}
{/if}
