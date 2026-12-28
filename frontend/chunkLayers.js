import { existsSync, readdirSync, readFileSync } from 'fs'
import path from 'path'
import { fileURLToPath } from 'url'

const src = fileURLToPath(new URL('src', import.meta.url)).replaceAll('\\', '/')
const routes = `${src}/routes`

/** What every page loads: the root layout and the route matchers. */
const root = [
	`${routes}/+layout.svelte`,
	...readdirSync(`${src}/params`)
		.filter((f) => !/\.(test|spec)\./.test(f))
		.map((f) => `${src}/params/${f}`)
]
const publicApp = [...root, `${routes}/public/[workspace]/[...secret]/+page.svelte`]
const signedInRoot = [...root, `${routes}/(root)/+layout.svelte`]
const login = [...signedInRoot, `${routes}/(root)/(logged)/user/(user)/login/+page.svelte`]
const appShell = [...signedInRoot, `${routes}/(root)/(logged)/+layout.svelte`]
const home = [...appShell, `${routes}/(root)/(logged)/+page.svelte`]

/** Folders of pages that should not download the app shell. */
const lightFolders = [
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
]

function pageFiles(folder) {
	const dir = `${routes}/${folder}`
	if (!existsSync(dir)) throw new Error(`${dir} does not exist; update chunkLayers.js`)
	return (
		readdirSync(dir, { recursive: true })
			.map((f) => `${dir}/${f.replaceAll('\\', '/')}`)
			.filter((f) => /^\+(page|layout)[^/]*\.(svelte|js|ts)$/.test(path.posix.basename(f)))
			// As heavy as the editors, unlike their neighbours.
			.filter((f) => !/\/\(user\)\/(workspaces|instance_settings)\//.test(f))
	)
}

// These re-export every icon, whichever ones the importer names.
const iconBarrel = /\/lucide-svelte\/dist\/(lucide-svelte|icons\/index|aliases\/[^/]+)\.js$/
const isIcon = (id) => /\/lucide-svelte\/dist\/icons\/[^/]+\.svelte$/.test(id)

/** The icon files a module imports by name through the barrel. */
function namedIcons(ctx, info, barrelId) {
	const icons = path.posix.join(path.posix.dirname(barrelId), 'icons')
	const names = [
		...(info.code ?? '').matchAll(/import\s*\{([^}]*)\}\s*from\s*['"]lucide-svelte['"]/g)
	]
		.flatMap((m) => m[1].split(','))
		.map((name) => name.trim().split(/\s+as\s+/)[0])
	return names.map((name) => iconFiles(icons).get(name)).filter((id) => id && ctx.getModuleInfo(id))
}

let iconFileByName
function iconFiles(icons) {
	if (iconFileByName) return iconFileByName
	iconFileByName = new Map()
	const read = (file) => readFileSync(`${icons}/${file}`, 'utf8')
	for (const barrel of [
		'index',
		'../aliases/aliases',
		'../aliases/prefixed',
		'../aliases/suffixed'
	]) {
		const exports = read(`${barrel}.js`).matchAll(/default as (\w+) \} from '.*\/([^/']+)'/g)
		for (const [, name, file] of exports) {
			// Aliases go through a `.js` file, which for a renamed icon points at another name.
			const icon = file.endsWith('.js')
				? read(file).match(/from ['"]\.\/([^'"]+\.svelte)['"]/)?.[1]
				: file
			iconFileByName.set(name, `${icons}/${icon}`)
		}
	}
	return iconFileByName
}

function closure(ctx, entries) {
	const seen = new Set()
	const queue = [...entries]
	while (queue.length) {
		const id = queue.pop()
		if (seen.has(id)) continue
		seen.add(id)
		const info = ctx.getModuleInfo(id)
		for (const imported of info?.importedIds ?? []) {
			if (iconBarrel.test(imported)) queue.push(...namedIcons(ctx, info, imported))
			else queue.push(imported)
		}
	}
	return seen
}

function layerByModule(ctx) {
	// The app viewer is what public apps open.
	const light = [
		...login,
		`${src}/lib/components/apps/editor/AppPreview.svelte`,
		`${routes}/(styled)/+layout.svelte`,
		...lightFolders.flatMap(pageFiles)
	]
	for (const id of [...publicApp, ...light, ...home]) {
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
	// An icon imports only the `root` and `icon-base` groups, so any grouping of icons is free of
	// cycles. Merging them by size (`entriesAwareMergeThreshold`) is not an option: it varies between
	// builds of the same source, and the amd64 and arm64 images must serve the same file names.
	for (const id of closure(ctx, home)) {
		if (isIcon(id) && !inLogin.has(id)) layerOf.set(id, 'icons')
	}
	return layerOf
}

/**
 * Chunk groups that put most of what login and the app shell load in a few large chunks. Left alone
 * the bundler makes a chunk per set of pages that share a module, most of them under 1 KB.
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
		{ name: 'icon-base', test: /[\\/]lucide-svelte[\\/]dist[\\/]Icon\.svelte$/, priority: 5 },
		layer('public-and-login', { priority: 4 }),
		layer('login', { priority: 3 }),
		layer('icons', { priority: 3 }),
		// One chunk per set of pages: in a single one, each light page would load all of it.
		layer('light', { priority: 2, entriesAware: true }),
		layer('shell', { priority: 1 })
	]
}
