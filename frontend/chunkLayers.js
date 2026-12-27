import { readdirSync } from 'fs'
import path from 'path'
import { fileURLToPath } from 'url'

const src = fileURLToPath(new URL('src', import.meta.url)).replaceAll('\\', '/')
const routes = `${src}/routes`

/** What every page loads: the root layout and the route matchers. */
const root = [
	`${routes}/+layout.svelte`,
	...readdirSync(`${src}/params`).map((f) => `${src}/params/${f}`)
]
const publicApp = [...root, `${routes}/public/[workspace]/[...secret]/+page.svelte`]
const signedInRoot = [...root, `${routes}/(root)/+layout.svelte`]
const login = [...signedInRoot, `${routes}/(root)/(logged)/user/(user)/login/+page.svelte`]
const appShell = [...signedInRoot, `${routes}/(root)/(logged)/+layout.svelte`]

/** Pages that should not download the app shell, and the app viewer that public apps open. */
const light = [
	...login,
	`${src}/lib/components/apps/editor/AppPreview.svelte`,
	`${routes}/(styled)/+layout.svelte`,
	...[
		'public',
		'a',
		'oauth',
		'(styled)/user',
		'(styled)/oauth',
		'(styled)/app_embed',
		'(styled)/gh_success',
		'(styled)/secure_input',
		'(root)/(logged)/user',
		'(root)/(logged)/oauth'
	].flatMap(pageFiles)
]

function pageFiles(dir) {
	return (
		readdirSync(`${routes}/${dir}`, { recursive: true })
			.map((f) => `${routes}/${dir}/${f.replaceAll('\\', '/')}`)
			.filter((f) => /^\+(page|layout)[^/]*\.(svelte|js|ts)$/.test(path.posix.basename(f)))
			// As heavy as the editors, unlike their neighbours.
			.filter((f) => !/\/\(user\)\/(workspaces|instance_settings)\//.test(f))
	)
}

// These re-export every icon, whichever ones the importer names.
const iconBarrel = /\/lucide-svelte\/dist\/(lucide-svelte|icons\/index|aliases\/[^/]+)\.js$/

function closure(ctx, entries) {
	const seen = new Set()
	const queue = [...entries]
	while (queue.length) {
		const id = queue.pop()
		if (seen.has(id) || iconBarrel.test(id)) continue
		seen.add(id)
		queue.push(...(ctx.getModuleInfo(id)?.importedIds ?? []))
	}
	return seen
}

function layerByModule(ctx) {
	for (const id of [...publicApp, ...light, ...appShell]) {
		if (!ctx.getModuleInfo(id)) throw new Error(`${id} is not in the build; update chunkLayers.js`)
	}
	const [inLogin, inShell] = [closure(ctx, login), closure(ctx, appShell)]
	const layers = {
		root: closure(ctx, root),
		'public-and-login': closure(ctx, publicApp).intersection(inLogin),
		login: inLogin.intersection(inShell),
		light: closure(ctx, light).intersection(inShell),
		shell: inShell
	}
	const layerOf = new Map()
	for (const [layer, ids] of Object.entries(layers)) {
		for (const id of ids) if (!layerOf.has(id)) layerOf.set(id, layer)
	}
	return layerOf
}

/**
 * Chunk groups that give login and the app shell a few large chunks. Left alone the bundler makes
 * a chunk of every module shared by a different set of pages, most of them under 1 KB.
 *
 * A layer is everything some pages import, minus earlier layers, so its imports are all in it or in
 * earlier ones. Grouping by anything else can make chunks import each other in a cycle, which
 * crashes the app on load (docs/frontend-import-cycles.md).
 */
export function chunkLayers() {
	let layerOf
	const layer = (name, options) => ({
		name: (id, ctx) => ((layerOf ??= layerByModule(ctx)).get(id) === name ? name : null),
		...options
	})
	// By priority: a group also takes what its modules import, so an earlier layer comes first.
	return [
		layer('root', { priority: 6 }),
		// One chunk per set of pages, small ones merged.
		{
			name: 'icons',
			test: /[\\/]node_modules[\\/]lucide-svelte[\\/]/,
			priority: 5,
			entriesAware: true,
			entriesAwareMergeThreshold: 30_000
		},
		layer('public-and-login', { priority: 4 }),
		layer('login', { priority: 3 }),
		// One chunk per set of pages: in a single one, each light page would load all of it.
		layer('light', { priority: 2, entriesAware: true }),
		layer('shell', { priority: 1 })
	]
}
