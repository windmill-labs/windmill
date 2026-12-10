// Not the `$lib/gen` barrel: public app pages reach this module, and must not load the client.
import { apiPath } from '$lib/apiPathParams'
import { OpenAPI } from '$lib/gen/core/OpenAPI'

type LucideIcon = { kind: 'lucide'; name: string; color: string }
/** An app's icon as a whole read and a draft hold it: an image carries its data URL. */
export type WholeAppIcon = LucideIcon | { kind: 'image'; src: string }
/** An app's icon as the app list and the lite read return it: an image carries only its hash,
 *  which its URL is drawn from. A write naming an image by hash keeps the image the app stores
 *  under it, a Lucide icon set since included. */
export type AppIconRef = LucideIcon | { kind: 'image'; hash: string }
/** The icon an app's author picks for it, in either shape. */
export type AppIcon = WholeAppIcon | AppIconRef

/** An icon as the API returns it, or `undefined` for none or a shape this client cannot draw. */
export function asAppIcon(icon: unknown): AppIcon | undefined {
	if (!icon || typeof icon !== 'object') return undefined
	const i = icon as Record<string, unknown>
	if (i.kind === 'lucide' && typeof i.name === 'string' && typeof i.color === 'string') {
		return { kind: 'lucide', name: i.name, color: i.color }
	}
	if (i.kind === 'image' && typeof i.src === 'string') return { kind: 'image', src: i.src }
	if (i.kind === 'image' && typeof i.hash === 'string') return { kind: 'image', hash: i.hash }
	return undefined
}

/** An icon without its image data, for a list kept in browser storage: an image is drawn from
 *  the icon endpoint at its hash, and one without a hash (never deployed) is left out. */
export function asAppIconRef(icon: unknown): AppIconRef | undefined {
	const parsed = asAppIcon(icon)
	return parsed?.kind === 'image' && 'src' in parsed ? undefined : parsed
}

/** The icon a draft gives its app, `undefined` for none. A draft stores a removed icon as `null`,
 *  and one without the key predates icons and keeps the deployed icon. */
export function draftIcon(
	draft: { icon?: unknown } | null | undefined,
	deployed: unknown
): AppIcon | undefined {
	return asAppIcon(draft?.icon !== undefined ? draft.icon : deployed)
}

/** The `icon` field of an app write. An update keeps the deployed icon when the field is absent,
 *  so removing it takes an explicit `null`; a create has nothing to remove. */
export function iconField(icon: AppIcon | null | undefined, update: true): { icon: AppIcon | null }
export function iconField(icon: AppIcon | null | undefined, update: false): { icon?: AppIcon }
export function iconField(
	icon: AppIcon | null | undefined,
	update: boolean
): { icon?: AppIcon | null } {
	return icon ? { icon } : update ? { icon: null } : {}
}

export function sameAppIcon(a: AppIcon | undefined, b: AppIcon | undefined): boolean {
	if (!a || !b) return a === b
	if (a.kind === 'lucide' && b.kind === 'lucide') return a.name === b.name && a.color === b.color
	if (a.kind === 'image' && b.kind === 'image') {
		return 'src' in a && 'src' in b
			? a.src === b.src
			: 'hash' in a && 'hash' in b && a.hash === b.hash
	}
	return false
}

/** Where an image icon is drawn from: its data URL, else the icon endpoint at the image's hash,
 *  which the browser keeps until the image changes. */
export function appIconImageSrc(
	icon: Extract<AppIcon, { kind: 'image' }>,
	workspace: string,
	path: string
): string {
	if ('src' in icon) return icon.src
	return (
		OpenAPI.BASE + apiPath`/w/${workspace}/apps/icon/${path}?v=${encodeURIComponent(icon.hash)}`
	)
}

/** The sizes the icon PNG endpoint draws (`SIZES` in `app_icon_png.rs`). */
export type AppIconPngSize = 64 | 180 | 192 | 512

/** The app's icon as a PNG the server draws, for Safari, which draws a tab or installed app's
 *  icon from neither an SVG nor a `data:` URL. The URL carries the icon's version
 *  (`icon_version` in `app_icon_png.rs`), so the browser keeps the PNG until the icon changes.
 *  `undefined` for an image not deployed yet, which has no hash. */
export function appIconPngUrl(
	icon: AppIcon,
	workspace: string,
	path: string,
	size: AppIconPngSize = 64
): string | undefined {
	const version =
		icon.kind === 'lucide'
			? `${icon.name}.${icon.color.replace(/^#/, '')}`
			: 'hash' in icon
				? icon.hash
				: undefined
	if (version === undefined) return undefined
	return (
		OpenAPI.BASE +
		apiPath`/w/${workspace}/apps/icon_png/${path}?size=${size}&v=${encodeURIComponent(version)}`
	)
}

/** The web app manifest that installs the app on its own, with its icon PNGs. The server reads
 *  it as the viewer, so its `<link rel="manifest">` needs `crossorigin="use-credentials"`. */
export function appManifestUrl(workspace: string, path: string): string {
	return OpenAPI.BASE + apiPath`/w/${workspace}/apps/manifest/${path}`
}

/** A browser tab icon for an app icon, `undefined` where it cannot be drawn. */
export async function appIconFaviconHref(
	icon: AppIcon,
	workspace: string,
	path: string
): Promise<string | undefined> {
	if (icon.kind === 'image') {
		return await roundedFaviconHref(appIconImageSrc(icon, workspace, path)).catch(() => undefined)
	}
	const { lucideIconSvg } = await import('./lucideByName')
	const svg = await lucideIconSvg(icon.name, icon.color)
	return svg ? `data:image/svg+xml,${encodeURIComponent(svg)}` : undefined
}

/** The image on the badge's rounded square, as `lucideIconSvg` draws a Lucide icon (`rx` 14 of
 *  64): the stored image is square, and only the page's CSS rounds it elsewhere. */
async function roundedFaviconHref(src: string): Promise<string> {
	const side = 64
	const img = await loadImage(src)
	const canvas = document.createElement('canvas')
	canvas.width = canvas.height = side
	const ctx = canvas.getContext('2d')
	if (!ctx) return src
	ctx.beginPath()
	ctx.roundRect(0, 0, side, side, 14)
	ctx.clip()
	ctx.imageSmoothingQuality = 'high'
	ctx.drawImage(img, 0, 0, side, side)
	return canvas.toDataURL('image/png')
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

const ICON_SIDE = 512

/** An uploaded image, loaded for cropping. `src` is an object URL its owner revokes. */
export type IconSource = { img: HTMLImageElement; src: string; width: number; height: number }

export async function loadIconSource(file: File): Promise<IconSource> {
	const src = URL.createObjectURL(file)
	try {
		const img = await loadImage(src)
		// An SVG without width and height reports no size; it is drawn as a square.
		const width = img.naturalWidth || ICON_SIDE
		const height = img.naturalHeight || ICON_SIDE
		return { img, src, width, height }
	} catch (e) {
		URL.revokeObjectURL(src)
		throw e
	}
}

/** Where the image lies in the icon's square, in fractions of its side. It may overflow the
 *  square, which crops it, or leave margins, which stay transparent. */
export type IconPlacement = { x: number; y: number; width: number; height: number }

/** The server refuses a longer data URL (`MAX_IMAGE_DATA_URL_LEN` in `app_icon.rs`). */
export const MAX_ICON_DATA_URL_LENGTH = 64 * 1024

const ICON_QUALITIES = [0.9, 0.8, 0.7, 0.6, 0.5, 0.4, 0.3]

/** The first encoding at a quality that fits under the server's limit, else the smallest tried. */
function encodeToFit(canvas: HTMLCanvasElement, type: string): string {
	let src = ''
	for (const quality of ICON_QUALITIES) {
		src = canvas.toDataURL(type, quality)
		if (src.length <= MAX_ICON_DATA_URL_LENGTH) break
	}
	return src
}

/** The icon the app stores: the image placed in a 512 px square, in WebP where the browser
 * encodes it, at the highest quality that fits under the server's limit. */
export function appIconFromImage(img: HTMLImageElement, at: IconPlacement): AppIcon {
	const canvas = document.createElement('canvas')
	canvas.width = canvas.height = ICON_SIDE
	const ctx = canvas.getContext('2d')
	if (!ctx) throw new Error('Could not read the image')
	ctx.drawImage(
		img,
		at.x * ICON_SIDE,
		at.y * ICON_SIDE,
		at.width * ICON_SIDE,
		at.height * ICON_SIDE
	)
	// A browser that cannot encode WebP returns a PNG, which ignores the quality; a flat logo still
	// fits that way and keeps its transparency, a photo goes to JPEG.
	const webp = encodeToFit(canvas, 'image/webp')
	if (webp.length <= MAX_ICON_DATA_URL_LENGTH) {
		return { kind: 'image', src: webp }
	}
	ctx.globalCompositeOperation = 'destination-over'
	ctx.fillStyle = '#ffffff'
	ctx.fillRect(0, 0, ICON_SIDE, ICON_SIDE)
	const jpeg = encodeToFit(canvas, 'image/jpeg')
	if (jpeg.length > MAX_ICON_DATA_URL_LENGTH) {
		throw new Error('This image is too detailed to fit in an icon')
	}
	return { kind: 'image', src: jpeg }
}
