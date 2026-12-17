import { mount, unmount, type Component } from 'svelte'

/**
 * Lucide icons by name, from the bundled lucide-svelte rather than a CDN, so an instance without
 * internet still draws an app's icon. The picker lists lucide-static 0.367.0's names; the ones
 * renamed since resolve through lucide-svelte's alias modules (`home` → `house`).
 *
 * One lazy chunk per icon: the glob's table of ~1850 entries is why this module is itself only
 * imported once an app with a Lucide icon is drawn.
 */
const modules = import.meta.glob('/node_modules/lucide-svelte/dist/icons/*.js', {
	import: 'default'
}) as Record<string, () => Promise<Component<any>>>

const loaded = new Map<string, Promise<Component<any> | undefined>>()

export function loadLucideIcon(name: string): Promise<Component<any> | undefined> {
	let icon = loaded.get(name)
	if (!icon) {
		const load = modules[`/node_modules/lucide-svelte/dist/icons/${name}.js`]
		icon = load ? load().catch(() => undefined) : Promise.resolve(undefined)
		loaded.set(name, icon)
	}
	return icon
}

/** A Lucide icon as a self-contained SVG: a white glyph on a rounded square of `color`, for a
 * browser tab icon. `undefined` for a name the bundle does not have. */
export async function lucideIconSvg(name: string, color: string): Promise<string | undefined> {
	const Icon = await loadLucideIcon(name)
	if (!Icon) return undefined
	const target = document.createElement('div')
	const instance = mount(Icon, { target, props: { size: 40, color: '#ffffff', strokeWidth: 2.25 } })
	const glyph = target.querySelector('svg')
	glyph?.setAttribute('x', '12')
	glyph?.setAttribute('y', '12')
	glyph?.removeAttribute('class')
	const inner = glyph ? new XMLSerializer().serializeToString(glyph) : ''
	unmount(instance)
	return (
		'<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 64 64">' +
		`<rect width="64" height="64" rx="14" fill="${color}"/>${inner}</svg>`
	)
}
