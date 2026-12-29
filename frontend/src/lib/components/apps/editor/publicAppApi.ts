// The public app routes (`/public/...`, `/a/...`) render a raw app as little more than its
// bundle's iframe, so they must not statically import the generated client, `$lib/stores`
// or `$lib/utils`: each drags in most of the app shell. `vite.config.js`
// (`assertLeanPublicAppRoutes`) fails the build if they do. Anything heavier is imported
// lazily by the branch that needs it.
import { OpenAPI } from '$lib/gen/core/OpenAPI'
import type { AppWithLastVersion, User } from '$lib/gen/types.gen'
import type { UserExt } from '$lib/stores'
import { mapUserToUserExt } from '$lib/userExt'
import { encodePathParam } from '$lib/apiPathParams'
import { applyDarkModeVariant } from '$lib/darkModeVariant'

export type PublicAppValue = AppWithLastVersion & { value: any; workspace_id?: string }

/** `sdkConsent`: the viewer accepted the frontend-SDK permission prompt. `isolate`: the
 * viewer declined the trust prompt, so the app renders sandboxed whatever its policy. */
export type EmbedTokenOpts = { sdkConsent?: boolean; isolate?: boolean }

export function embedTokenQuery(opts?: EmbedTokenOpts): string {
	const q = new URLSearchParams()
	if (opts?.sdkConsent) q.set('sdk_consent', 'true')
	if (opts?.isolate) q.set('isolate', 'true')
	const s = q.toString()
	return s ? `?${s}` : ''
}

declare global {
	interface Window {
		/** Responses `app.html` requested before any module loaded, keyed by URL. */
		__wmPublicAppPrefetch?: Record<string, Promise<Response>>
		/** In the sandboxed viewer frame, the theme of the page embedding it (`wm_embed_theme`). */
		__wmEmbedDark?: boolean
	}
}

/** Carries `status` like the generated client's `ApiError`, which callers branch on. */
export class PublicApiError extends Error {
	constructor(public status: number) {
		super(`Request failed with status ${status}`)
	}
}

/** Prefetched responses answer for the credential the page loaded with; call this when it
 * changes (a sign-in or logout on the page) so later reads go to the network. */
export function dropPrefetched(): void {
	delete window.__wmPublicAppPrefetch
}

function takePrefetched(url: string): Promise<Response> | undefined {
	const prefetched = window.__wmPublicAppPrefetch
	const res = prefetched?.[url]
	if (res) delete prefetched![url]
	return res
}

/** GET an API path with the page credential: the bearer token in `OpenAPI.TOKEN` when the
 * share link carries one, the session cookie otherwise. A prefetched response is only
 * taken in the cookie case, which is the only credential `app.html` sends. */
export async function publicGet<T>(path: string): Promise<T> {
	const url = `${OpenAPI.BASE}${path}`
	const token = typeof OpenAPI.TOKEN === 'string' && OpenAPI.TOKEN ? OpenAPI.TOKEN : undefined
	const res = await ((!token && takePrefetched(url)) ||
		fetch(url, {
			// As the generated client does: the opaque viewer frame is cross-origin to the
			// API, whose `Access-Control-Allow-Origin: *` refuses a credentialed request.
			credentials: OpenAPI.WITH_CREDENTIALS ? OpenAPI.CREDENTIALS : undefined,
			headers: token ? { Authorization: `Bearer ${token}` } : {}
		}))
	if (!res.ok) throw new PublicApiError(res.status)
	return (res.headers.get('content-type')?.includes('json') ? res.json() : res.text()) as T
}

// Bumped by every show and reset: a load that finishes after a later one must not set the icon.
let iconGeneration = 0
let iconShown = false

/** The page's tab icon for one public page: `show` draws the app's icon from an embed token
 * response, `dispose` (on unmount) restores the default and ignores later `show` calls, as an
 * embed token response can arrive after the page left. */
export function publicAppTabIcon() {
	let disposed = false
	return {
		show(resp: { icon?: unknown; workspace_id?: string; app_path?: string }): void {
			if (!disposed) void showAppIconInTab(resp)
		},
		dispose(): void {
			disposed = true
			iconGeneration++
			void clearShownIcon()
		}
	}
}

/** The icon code loads only for a response with an icon, so an app without one costs the page
 * nothing. */
async function showAppIconInTab(resp: {
	icon?: unknown
	workspace_id?: string
	app_path?: string
}): Promise<void> {
	const generation = ++iconGeneration
	if (!resp.icon) return clearShownIcon()
	const [{ asAppIcon, appIconFaviconHref }, { setFavicon }] = await Promise.all([
		import('$lib/components/apps/appIcon'),
		import('$lib/favicon')
	])
	const icon = asAppIcon(resp.icon)
	const href = icon
		? await appIconFaviconHref(icon, resp.workspace_id ?? '', resp.app_path ?? '').catch(
				() => undefined
			)
		: undefined
	if (generation !== iconGeneration) return
	if (!href) return clearShownIcon()
	setFavicon(href)
	iconShown = true
}

async function clearShownIcon(): Promise<void> {
	if (!iconShown) return
	iconShown = false
	const { resetFavicon } = await import('$lib/favicon')
	resetFavicon()
}

export async function getUserExtOrUndefined(workspace: string): Promise<UserExt | undefined> {
	try {
		return mapUserToUserExt(
			await publicGet<User>(`/w/${encodePathParam('workspace', workspace)}/users/whoami`),
			workspace
		)
	} catch {
		return undefined
	}
}

/** Only fades the "Powered by" badge, so a failure is not worth surfacing. */
export async function getLicenseOrUndefined(): Promise<string | undefined> {
	try {
		return (await publicGet<string>('/ee_license')) || undefined
	} catch {
		return undefined
	}
}

let appCss: Promise<unknown> | undefined
/** The app-wide stylesheet, which these routes need only off the raw-app path: sign-in,
 * errors, skeletons and low-code apps. A raw app's bundle brings its own styles. */
export function loadAppCss(): Promise<unknown> {
	applyViewerDarkMode()
	return (appCss ??= import('$lib/assets/app.css'))
}

/** These routes skip the layout that sets `dark` on `<html>`, so every styled render here,
 * the frame's own pages (moved, not found, sign-in) included, must set it itself. */
export function applyViewerDarkMode(): void {
	const mode =
		window.localStorage.getItem('dark-mode') ??
		(window.matchMedia('(prefers-color-scheme: dark)').matches ? 'dark' : 'light')
	document.documentElement.classList.toggle('dark', window.__wmEmbedDark ?? mode === 'dark')
	applyDarkModeVariant()
}

let appSetsTheme = false
/** Called with the `darkMode` of the low-code app on the page: unset means it follows the viewer. */
export function setAppDarkMode(darkMode: boolean | null | undefined): void {
	appSetsTheme = darkMode != null
}

/** The embedding page's theme, received by the sandboxed viewer when it loads and on each change.
 * An app that sets its own theme keeps it. */
export function onEmbedTheme(dark: boolean): void {
	window.__wmEmbedDark = dark
	if (!appSetsTheme) applyViewerDarkMode()
}
