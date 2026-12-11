import { BROWSER } from 'esm-env'
import { goto } from '$app/navigation'
import { appIconImageSrc, defaultIconColor, type AppIcon } from './appIcon'

/** What the console layout links as the page's manifest: an app page links its own, so the
 * browser installs that app rather than the console. */
export const pageManifest = $state<{ href?: string; name?: string }>({})

type InstallPromptEvent = Event & {
	prompt(): Promise<void>
	userChoice: Promise<{ outcome: 'accepted' | 'dismissed' }>
}

/** Chromium's install prompt, fired once the linked manifest is installable. */
export const installPrompt = $state<{ event?: InstallPromptEvent; manifest?: string }>({})

if (BROWSER) {
	window.addEventListener('beforeinstallprompt', (e) => {
		e.preventDefault()
		installPrompt.event = e as InstallPromptEvent
		// An event fired for the console's manifest would install the console, not the app.
		installPrompt.manifest = document.querySelector<HTMLLinkElement>('link[rel=manifest]')?.href
	})
	window.addEventListener('appinstalled', () => {
		installPrompt.event = undefined
	})
}

const isSafari =
	BROWSER && /^((?!chrome|chromium|android|crios|fxios|edg).)*safari/i.test(navigator.userAgent)

/** How this browser installs a page as an app when the page cannot prompt for it: Safari and
 * every iOS browser only from their own Add to Dock / Home Screen menus, Chromium from its menu
 * once it judges the page installable, Firefox from its own menus on Android and on Windows from
 * version 144 (143 installs the bare origin, ignoring the manifest's start_url), and other
 * browsers not at all. */
export type InstallRoute = 'safari-mac' | 'ios' | 'chrome' | 'edge' | 'android' | 'firefox' | 'none'

export const installRoute: InstallRoute = BROWSER ? detectInstallRoute() : 'none'

function detectInstallRoute(): InstallRoute {
	const ua = navigator.userAgent
	// iPadOS reports itself as a Mac; its touch screen gives it away.
	const ios = /iPhone|iPad|iPod/.test(ua) || (/Macintosh/.test(ua) && navigator.maxTouchPoints > 1)
	if (ios) return 'ios'
	if (isSafari) return 'safari-mac'
	if ('onbeforeinstallprompt' in window) {
		if (/Android/.test(ua)) return 'android'
		return /Edg\//.test(ua) ? 'edge' : 'chrome'
	}
	const firefox = Number(/Firefox\/(\d+)/.exec(ua)?.[1] ?? 0)
	if (firefox && (/Android/.test(ua) || (/Windows/.test(ua) && firefox >= 144))) return 'firefox'
	return 'none'
}

const INSTALL_STEPS_KEY = 'wm_install_steps'

// The installed app itself: Safari opens a Dock or Home Screen app standalone.
const inInstalledApp =
	BROWSER &&
	(window.matchMedia('(display-mode: standalone)').matches ||
		(navigator as { standalone?: boolean }).standalone === true)

/** The app (`<workspace>:<path>`) whose Safari install steps the tab shows until the user says
 * they are done. Kept in sessionStorage because the tab cannot see the install happen, and the
 * steps must outlive the switch to the app alone and any reload. */
export const installSteps = $state<{ app?: string }>({
	app: BROWSER && !inInstalledApp ? (readInstallSteps() ?? undefined) : undefined
})

function readInstallSteps(): string | null {
	try {
		return sessionStorage.getItem(INSTALL_STEPS_KEY)
	} catch {
		return null
	}
}

export function installStepsId(workspace: string, path: string): string {
	return `${workspace}:${path}`
}

/** Shows the app alone, the page Safari adds, with the steps to add it above it. */
export async function startInstallSteps(workspace: string, path: string): Promise<void> {
	installSteps.app = installStepsId(workspace, path)
	try {
		sessionStorage.setItem(INSTALL_STEPS_KEY, installSteps.app)
	} catch {}
	await goto(installedAppUrl(workspace, path))
}

export function endInstallSteps(): void {
	installSteps.app = undefined
	try {
		sessionStorage.removeItem(INSTALL_STEPS_KEY)
	} catch {}
}

/** The name an app installs under: its summary, else its path's last segment, since a Dock entry
 * named `u/admin/…` reads badly and gives every app of a folder the same initials. */
export function installedAppName(summary: string | undefined, path: string): string {
	return summary?.trim() || path.split('/').pop() || path
}

/** The address an installed app opens: the app alone, without the workspace navigation. */
export function installedAppUrl(workspace: string, path: string): string {
	return `${window.location.origin}/apps/get/${path}?workspace=${encodeURIComponent(workspace)}&nomenubar=true`
}

function initials(name: string): string {
	const words = name.split(/[^\p{L}\p{N}]+/u).filter(Boolean)
	if (words.length === 0) return '?'
	return (words.length > 1 ? words[0][0] + words[1][0] : words[0].slice(0, 2)).toUpperCase()
}

function loadImage(src: string): Promise<HTMLImageElement> {
	return new Promise((resolve, reject) => {
		const img = new Image()
		img.onload = () => resolve(img)
		img.onerror = () => reject(new Error('Could not load the icon image'))
		img.src = src
	})
}

/** Draws an app's icon as a PNG data URL, in the shape the macOS Dock gives app icons: a rounded
 * square inside a 10% margin. Without an icon it draws the name's initials. */
async function renderDockIcon(
	icon: AppIcon | undefined,
	name: string,
	workspace: string,
	path: string,
	size: number
): Promise<string> {
	const canvas = document.createElement('canvas')
	canvas.width = canvas.height = size
	const ctx = canvas.getContext('2d')
	if (!ctx) return `${window.location.origin}/pwa-512.png`
	const inset = size * 0.1
	const side = size - 2 * inset
	ctx.beginPath()
	ctx.roundRect(inset, inset, side, side, side * 0.225)
	if (icon?.kind === 'image') {
		const src = appIconImageSrc(icon, workspace, path)
		if (!src) throw new Error('The icon image has no source')
		const img = await loadImage(src)
		ctx.save()
		ctx.clip()
		// A transparent logo sits on white, as it would on a light page.
		ctx.fillStyle = '#ffffff'
		ctx.fillRect(inset, inset, side, side)
		ctx.drawImage(img, inset, inset, side, side)
		ctx.restore()
	} else if (icon?.kind === 'lucide') {
		const { lucideIconSvg } = await import('./lucideByName')
		const svg = await lucideIconSvg(icon.name, icon.color)
		if (!svg) throw new Error(`No Lucide icon named ${icon.name}`)
		// Sized up front: Safari rasterizes an SVG at its own size before scaling it onto a canvas.
		const sized = svg.replace('<svg ', `<svg width="${side}" height="${side}" `)
		const img = await loadImage(`data:image/svg+xml;charset=utf-8,${encodeURIComponent(sized)}`)
		ctx.drawImage(img, inset, inset, side, side)
	} else {
		ctx.fillStyle = defaultIconColor(`${workspace}/${path}`)
		ctx.fill()
		ctx.fillStyle = '#ffffff'
		ctx.font = `600 ${Math.round(side * 0.42)}px Inter, system-ui, sans-serif`
		ctx.textAlign = 'center'
		ctx.textBaseline = 'middle'
		ctx.fillText(initials(name), size / 2, size / 2 + side * 0.03)
	}
	return canvas.toDataURL('image/png')
}

/** Links a manifest that installs one app as its own desktop app; returns the unlink. The icons
 * are drawn first, so the link appears once they are ready. */
export function linkAppManifest(
	workspace: string,
	path: string,
	name: string,
	icon: AppIcon | undefined
): () => void {
	let unlinked = false
	let href: string | undefined
	let touchIcon: HTMLLinkElement | null = null
	let consoleTouchIcon: string | undefined
	const draw = (size: number) =>
		renderDockIcon(icon, name, workspace, path, size).catch((e) => {
			console.warn('Falling back to the default app icon', e)
			return renderDockIcon(undefined, name, workspace, path, size)
		})
	void Promise.all([draw(192), draw(512)]).then(([small, large]) => {
		if (unlinked) return
		const appUrl = `${window.location.origin}/apps/get/${path}`
		const manifest = {
			// The browser keys an install by `id`; the workspace is part of it because two workspaces
			// can hold an app at the same path. Every URL is absolute: a blob: manifest resolves none.
			id: `${appUrl}?workspace=${encodeURIComponent(workspace)}`,
			name,
			short_name: name,
			start_url: installedAppUrl(workspace, path),
			scope: appUrl,
			display: 'standalone',
			background_color: '#fbfbfd',
			theme_color: '#fbfbfd',
			icons: [
				{ src: small, sizes: '192x192', type: 'image/png' },
				{ src: large, sizes: '512x512', type: 'image/png' }
			]
		}
		href = URL.createObjectURL(
			new Blob([JSON.stringify(manifest)], { type: 'application/manifest+json' })
		)
		pageManifest.href = href
		pageManifest.name = name
		// Safari's Add to Dock reads the page's touch icon, not the manifest.
		touchIcon = document.querySelector<HTMLLinkElement>('link[rel="apple-touch-icon"]')
		consoleTouchIcon = touchIcon?.getAttribute('href') ?? undefined
		touchIcon?.setAttribute('href', large)
	})
	return () => {
		unlinked = true
		if (href && pageManifest.href === href) {
			pageManifest.href = undefined
			pageManifest.name = undefined
			if (consoleTouchIcon) touchIcon?.setAttribute('href', consoleTouchIcon)
		}
		if (href) URL.revokeObjectURL(href)
	}
}
