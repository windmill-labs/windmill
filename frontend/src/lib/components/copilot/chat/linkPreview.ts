import { getContext, setContext } from 'svelte'
import { SvelteSet } from 'svelte/reactivity'
import { AiService } from '$lib/gen'
import { serviceFaviconHost } from './linkServices/index'

export type LinkPreview = { title?: string; description?: string; site_name?: string }

const LINK_CARDS = Symbol('link-cards')

/**
 * Turns on favicons and hover cards for the links rendered below. Favicons send each hostname
 * to Google, so only text the model writes to its own user opts in: runnable output shown to an
 * app's viewers can name internal services, and disclosing them is the app author's call.
 * `settled` must be false while the text streams: a half-written link names a half-written
 * host (`grafana.int` of `grafana.internal`), which the hostname filter cannot judge.
 */
export function setLinkCards(settled: () => boolean) {
	setContext(LINK_CARDS, settled)
}

/** Whether the links rendered here may show favicons and cards right now. */
export function linkCardsAllowed(): () => boolean {
	return getContext<(() => boolean) | undefined>(LINK_CARDS) ?? (() => false)
}

const previews = new Map<string, Promise<LinkPreview>>()

/** One request per URL per page load. An empty or failed preview is not kept: the server caches
 * a failed fetch only briefly, so the next hover asks it again. */
export function loadLinkPreview(workspace: string, url: string): Promise<LinkPreview> {
	let preview = previews.get(url)
	if (!preview) {
		preview = AiService.getLinkPreview({ workspace, requestBody: { url } })
			.catch((): LinkPreview => ({}))
			.then((p) => {
				if (!p.title && !p.description && !p.site_name) previews.delete(url)
				return p
			})
		previews.set(url, preview)
	}
	return preview
}

/** Hosts whose favicon failed to load; shared so every link to one host gives up together. */
export const failedFaviconHosts = new SvelteSet<string>()

// Favicons come from Google's public favicon service, which learns each hostname from the
// user's browser. Hit gstatic directly rather than www.google.com/s2/favicons: the s2 redirect
// hop carries no Cross-Origin-Resource-Policy header, so a cross-origin isolated page would
// block the image. The gstatic endpoint responds with CORP: cross-origin.
export function faviconUrl(hostname: string): string {
	return `https://t3.gstatic.com/faviconV2?client=SOCIAL&type=FAVICON&fallback_opts=TYPE,SIZE,URL&url=https://${encodeURIComponent(hostname)}&size=64`
}

const PRIVATE_SUFFIXES = [
	'.local',
	'.internal',
	'.lan',
	'.home',
	'.corp',
	'.intranet',
	'.localhost',
	'.localdomain',
	'.home.arpa',
	'.svc',
	'.test'
]

/**
 * The hostname of an http(s) link that may be sent to the favicon service, or undefined.
 * Excludes the Windmill server itself, IP literals and single-label or private-suffix names:
 * those name internal services, which must not reach a third party.
 */
export function faviconHostname(href: string | undefined): string | undefined {
	if (!href) return undefined
	let url: URL
	try {
		url = new URL(href, window.location.href)
	} catch {
		return undefined
	}
	if (url.protocol !== 'https:' && url.protocol !== 'http:') return undefined
	// A fully qualified name (`nas.local.`) is the same host as without its root dot.
	const host = url.hostname.toLowerCase().replace(/\.+$/, '')
	if (host === window.location.hostname.toLowerCase().replace(/\.+$/, '')) return undefined
	if (!host.includes('.') || host.startsWith('[') || /^[\d.]+$/.test(host)) return undefined
	if (host === 'localhost' || PRIVATE_SUFFIXES.some((s) => host.endsWith(s))) return undefined
	return serviceFaviconHost(host) ?? host.replace(/^www\./, '')
}
