// Not the `$lib/gen` barrel: public app pages reach this module, and must not load the client.
import { OpenAPI } from '$lib/gen/core/OpenAPI'

/** The icon an app's author picks for it. An image is held as `src`, its data URL, wherever the
 * app is read whole (an editor, a draft); the app list and the lite read return its `hash`
 * instead, and the image is then fetched by `appIconUrl`. */
export type AppIcon =
	| { kind: 'lucide'; name: string; color: string }
	| { kind: 'image'; src?: string; hash?: string }

/** An icon as the API returns it, or `undefined` for none or a shape this client cannot draw. */
export function asAppIcon(icon: unknown): AppIcon | undefined {
	if (!icon || typeof icon !== 'object') return undefined
	const i = icon as Record<string, unknown>
	if (i.kind === 'lucide' && typeof i.name === 'string' && typeof i.color === 'string') {
		return { kind: 'lucide', name: i.name, color: i.color }
	}
	if (i.kind === 'image' && (typeof i.src === 'string' || typeof i.hash === 'string')) {
		return {
			kind: 'image',
			...(typeof i.src === 'string' ? { src: i.src } : {}),
			...(typeof i.hash === 'string' ? { hash: i.hash } : {})
		}
	}
	return undefined
}

export function sameAppIcon(a: AppIcon | undefined, b: AppIcon | undefined): boolean {
	if (!a || !b) return a === b
	if (a.kind === 'lucide' && b.kind === 'lucide') return a.name === b.name && a.color === b.color
	if (a.kind === 'image' && b.kind === 'image') return a.src === b.src && a.hash === b.hash
	return false
}

/** Where an image icon is drawn from: its data URL when the app was read whole, else the icon
 * endpoint at the image's hash, which the browser keeps until the image changes. */
export function appIconImageSrc(
	icon: Extract<AppIcon, { kind: 'image' }>,
	workspace: string,
	path: string
): string | undefined {
	if (icon.src) return icon.src
	if (!icon.hash) return undefined
	return `${OpenAPI.BASE}/w/${encodeURIComponent(workspace)}/apps/icon/${path}?v=${icon.hash}`
}

/** A browser tab icon for an app icon, `undefined` where it cannot be drawn. */
export async function appIconFaviconHref(
	icon: AppIcon,
	workspace: string,
	path: string
): Promise<string | undefined> {
	if (icon.kind === 'image') return appIconImageSrc(icon, workspace, path)
	const { lucideIconSvg } = await import('./lucideByName')
	const svg = await lucideIconSvg(icon.name, icon.color)
	return svg ? `data:image/svg+xml,${encodeURIComponent(svg)}` : undefined
}

const DEFAULT_ICON_COLORS = [
	'#2563eb',
	'#7c3aed',
	'#db2777',
	'#ea580c',
	'#16a34a',
	'#0891b2',
	'#475569'
]

/** The color a newly picked Lucide icon starts on, stable per workspace and path. */
export function defaultIconColor(seed: string): string {
	let hash = 0
	for (const c of seed) hash = (hash * 31 + c.charCodeAt(0)) | 0
	return DEFAULT_ICON_COLORS[Math.abs(hash) % DEFAULT_ICON_COLORS.length]
}

function loadImage(src: string): Promise<HTMLImageElement> {
	return new Promise((resolve, reject) => {
		const img = new Image()
		img.onload = () => resolve(img)
		img.onerror = () => reject(new Error('Could not load the image'))
		img.src = src
	})
}

/** An uploaded image as the icon the app stores: center-cropped to 512 px, in WebP where the
 * browser encodes it, so it stays a few dozen KB in every whole read of the app. */
export async function appIconFromFile(file: File): Promise<AppIcon> {
	const url = URL.createObjectURL(file)
	try {
		const img = await loadImage(url)
		// An SVG without width and height reports no size; draw it at the target size.
		const w = img.naturalWidth || 512
		const h = img.naturalHeight || 512
		const crop = Math.min(w, h)
		const canvas = document.createElement('canvas')
		canvas.width = canvas.height = 512
		const ctx = canvas.getContext('2d')
		if (!ctx) throw new Error('Could not read the image')
		ctx.drawImage(img, (w - crop) / 2, (h - crop) / 2, crop, crop, 0, 0, 512, 512)
		const webp = canvas.toDataURL('image/webp', 0.9)
		// A browser that cannot encode WebP returns a PNG, which runs to hundreds of KB for a photo.
		if (webp.startsWith('data:image/webp') || webp.length < 200_000) {
			return { kind: 'image', src: webp }
		}
		ctx.globalCompositeOperation = 'destination-over'
		ctx.fillStyle = '#ffffff'
		ctx.fillRect(0, 0, 512, 512)
		return { kind: 'image', src: canvas.toDataURL('image/jpeg', 0.9) }
	} finally {
		URL.revokeObjectURL(url)
	}
}
