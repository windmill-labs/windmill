import type { SessionTarget } from './sessionState.svelte'
import { normalizePipelineFolder } from '$lib/utils/pipelineFolder'

// Maps a session's editor target to the canonical full-page Windmill route.
export function sessionTargetHref(target: SessionTarget | undefined): string | undefined {
	if (!target) return undefined
	if (target.kind === 'pipeline') {
		return `/pipeline/${encodeURIComponent(normalizePipelineFolder(target.path))}`
	}
	const seg =
		target.kind === 'script'
			? 'scripts/edit'
			: target.kind === 'flow'
				? 'flows/edit'
				: target.kind === 'raw_app'
					? 'apps_raw/edit'
					: undefined
	if (!seg) return undefined
	return `/${seg}/${target.path}`
}

// Point a preview tab's URL at a place inside the previewed editor (the flow
// step to select). The params are not part of the item's identity — every tab
// resolver strips the query (see previewRouter's barePath) — so they only ever
// steer where the editor opens. No-op without params.
export function withPreviewParams(
	url: string | undefined,
	params: Record<string, string> | undefined
): string | undefined {
	if (!url || !params) return url
	const qs = new URLSearchParams(params).toString()
	return qs ? `${url}${url.includes('?') ? '&' : '?'}${qs}` : url
}

// Force the global sidebar off in the previewed page (the sessions page already
// has its own navigation rail) by setting Windmill's `nomenubar` query flag.
// A session deliberately never switches the global workspaceStore, so the iframe
// must carry the session's effective workspace as `?workspace=` — the logged
// layout reads that param to scope the page, otherwise it renders against the
// navigation workspace (wrong data for a fork-scoped session). Returns a
// relative URL so the iframe stays same-origin.
export function withMenuHidden(url: string, workspaceId?: string): string {
	try {
		const u = new URL(url, 'http://_')
		u.searchParams.set('nomenubar', 'true')
		if (workspaceId) u.searchParams.set('workspace', workspaceId)
		return u.pathname + u.search + u.hash
	} catch {
		return url
	}
}

// Remembers `nomenubar` for the rest of this iframe's life. Navigating inside a preview drops
// the query param (client-side routing and full loads both), and the global nav must not pop
// back in. sessionStorage so it survives a reload within the frame; the top window never writes
// it, so an ordinary tab and the oauth callback still toggle normally.
export function rememberMenuHidden(url: URL): void {
	if (typeof window === 'undefined' || window.self === window.top) return
	if (url.searchParams.get('nomenubar') !== 'true') return
	try {
		sessionStorage.setItem('nomenubar_embedded', 'true')
	} catch {}
}

// Whether this page is shown without the workspace navigation. The layout drops the sidebar and
// the band's trail, so a page whose only control lives in the band has to carry it itself — see
// InWorkspaceAppViewer's Edit button. Read this rather than the raw query param: a preview tab
// that has navigated no longer carries it.
export function isMenuHidden(url: URL): boolean {
	return (
		url.searchParams.get('nomenubar') === 'true' ||
		url.pathname.startsWith('/oauth/callback/') ||
		isSessionPreviewFrame()
	)
}

// True when this window is a sessions-preview iframe: embedded, with the `nomenubar` flag
// the preview always sets and the logged layout stickies into sessionStorage.
export function isSessionPreviewFrame(): boolean {
	if (typeof window === 'undefined' || window.self === window.top) return false
	try {
		return sessionStorage.getItem('nomenubar_embedded') === 'true'
	} catch {
		return false
	}
}

// Open a page beside the current one: a new tab of the session when this window is one of its
// preview frames (a browser tab would leave the session), a new browser tab otherwise.
export function openBeside(href: string): void {
	if (isSessionPreviewFrame()) {
		try {
			window.parent.postMessage({ type: 'wm.session.openPage', href }, window.location.origin)
		} catch {}
		return
	}
	window.open(href, '_blank')
}

// Append `?workspace=` to a canonical route so a full-page navigation (e.g.
// "Open in workspace") lands on the session's effective workspace instead of
// the navigation workspace. Unlike withMenuHidden, the menu is kept visible —
// this leaves the session for the real workspace UI. No-op without a workspace.
export function withWorkspaceParam(url: string, workspaceId?: string): string {
	if (!workspaceId) return url
	try {
		const u = new URL(url, 'http://_')
		u.searchParams.set('workspace', workspaceId)
		return u.pathname + u.search + u.hash
	} catch {
		return url
	}
}
