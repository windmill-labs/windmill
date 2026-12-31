import { sveltekit } from '@sveltejs/kit/vite'
import { existsSync, readFileSync } from 'fs'
import { fileURLToPath } from 'url'
import { searchForWorkspaceRoot } from 'vite'
import mkcert from 'vite-plugin-mkcert'
import { chunkLayers } from './chunkLayers.js'

const file = fileURLToPath(new URL('package.json', import.meta.url))
const json = readFileSync(file, 'utf8')
// Only the version is exposed to the client (see `define` below). Defining the
// whole parsed package.json would inline it — scripts, dependency lists, ... —
// into every chunk that reads `__pkg__.version`.
const { version } = JSON.parse(json)

// The postinstall downloads the pinned UI Builder artifact into static/ui_builder,
// which SvelteKit serves at /ui_builder. Serve that directly; only proxy to a
// live UI Builder dev server on :4000 when the bundle is absent (mirrors the
// backend's static-vs-:4000 fallback). Delete static/ui_builder to develop the
// builder against :4000.
const uiBuilderStaticPresent = existsSync(
	fileURLToPath(new URL('static/ui_builder/app-preview.html', import.meta.url))
)

/**
 * Vite's preload helper (`__vitePreload`) checks every dependency of a dynamic import against
 * every `<link>` in the document before adding its own: with relative paths it walks
 * `document.getElementsByTagName('link')` reading each `href`. A route node here preloads
 * hundreds of chunks, so loading Home made that walk quadratic, ~40ms of a warm reload.
 *
 * The walk only has to catch links the helper did not add itself (its own are deduped by its
 * `seen` map), which are the ones already in the document when it first runs: those are
 * snapshotted once into a set. Patched in `renderChunk`, before the chunk's hash is taken, so
 * a cached copy of the unpatched helper is never served under the same name. Fails the build
 * when the helper no longer has the expected shape, so a Vite upgrade cannot silently bring
 * the walk back.
 */
function preloadWithoutLinkScan() {
	// Matches Vite's source and its minified form alike.
	const scan =
		/for\s*\(\s*let\s+(\w+)\s*=\s*(\w+)\.length\s*-\s*1\s*;\s*\1\s*>=\s*0\s*;\s*\1--\s*\)\s*\{\s*(?:const|let)\s+(\w+)\s*=\s*\2\[\1\]\s*;?\s*if\s*\(\s*\3\.href\s*===\s*(\w+)\s*&&\s*\(\s*!(\w+)\s*\|\|\s*\3\.rel\s*===\s*(["'`])stylesheet\6\s*\)\s*\)\s*return\s*;?\s*\}/
	const present = `function __wmLinkPresent(links, href, css) {
	const s = (__wmLinkPresent.s ??= (() => {
		const all = new Set(), sheets = new Set()
		for (const l of links) {
			all.add(l.href)
			if (l.rel === 'stylesheet') sheets.add(l.href)
		}
		return { all, sheets }
	})())
	return (css ? s.sheets : s.all).has(href)
}
`
	// The server pass has no preload helper to patch.
	let ssr = false
	let patched = 0
	return {
		name: 'wm-preload-without-link-scan',
		apply: 'build',
		configResolved(config) {
			ssr = !!config.build.ssr
		},
		renderChunk(code, chunk) {
			if (ssr || !code.includes('vite:preloadError')) return null
			if (!scan.test(code)) {
				this.error(
					`wm-preload-without-link-scan: ${chunk.fileName} holds Vite's preload helper, but not the link scan this plugin replaces. Check what the new helper does before dropping the plugin.`
				)
			}
			patched++
			return {
				code: present + code.replace(scan, 'if (__wmLinkPresent($2, $4, $5)) return;'),
				map: null
			}
		},
		generateBundle() {
			if (!ssr && patched === 0) {
				this.error("wm-preload-without-link-scan: no chunk holds Vite's preload helper")
			}
		}
	}
}

/**
 * Fail the build if the emitted chunks import each other in a cycle.
 *
 * A chunk's imports all evaluate before its own body, so in a cycle one member runs
 * while another has initialized nothing: its `const`/`class` exports read as
 * `undefined` and the app dies on load with "X is not a constructor" behind
 * SvelteKit's default 500 page. The module graph being acyclic is not enough —
 * chunk *grouping* alone can create one. See docs/frontend-import-cycles.md.
 */
function assertAcyclicChunks() {
	return {
		name: 'wm-assert-acyclic-chunks',
		generateBundle(_options, bundle) {
			const imports = new Map()
			for (const [file, chunk] of Object.entries(bundle)) {
				if (chunk.type === 'chunk') imports.set(file, chunk.imports ?? [])
			}
			const state = new Map() // file -> 'visiting' | 'done'
			const describe = (file) => {
				const chunk = bundle[file]
				const ids = chunk.moduleIds ?? Object.keys(chunk.modules ?? {})
				const own = ids.filter((id) => id.includes('/src/')).map((id) => id.split('/src/')[1])
				const shown = own.slice(0, 6).join(', ')
				return `  ${file}\n      ${shown}${own.length > 6 ? `, +${own.length - 6} more` : ''}`
			}
			for (const root of imports.keys()) {
				if (state.get(root)) continue
				const stack = [[root, 0]]
				const path = [root]
				state.set(root, 'visiting')
				while (stack.length) {
					const frame = stack[stack.length - 1]
					const deps = imports.get(frame[0]) ?? []
					if (frame[1] >= deps.length) {
						state.set(path.pop(), 'done')
						stack.pop()
						continue
					}
					const dep = deps[frame[1]++]
					if (state.get(dep) === 'visiting') {
						const cycle = path.slice(path.indexOf(dep)).concat(dep)
						this.error(
							`Cyclic chunk imports — this ships a runtime crash, see docs/frontend-import-cycles.md:\n` +
								cycle.map(describe).join('\n   ->\n')
						)
					}
					if (!state.has(dep) && imports.has(dep)) {
						state.set(dep, 'visiting')
						path.push(dep)
						stack.push([dep, 0])
					}
				}
			}
		}
	}
}

const idsOf = (chunk) => chunk.moduleIds ?? Object.keys(chunk.modules ?? {})

/** The files that loading the module whose id includes `entry` loads statically, itself included. */
function staticClosure(ctx, bundle, entry, hint) {
	const seen = new Set(
		Object.entries(bundle)
			.filter(([, c]) => c.type === 'chunk' && idsOf(c).some((id) => id.includes(entry)))
			.map(([file]) => file)
	)
	if (!seen.size) ctx.error(`No chunk contains ${entry}; update ${hint}`)
	// A Set visits what is added while it is iterated.
	for (const file of seen) {
		for (const dep of bundle[file].imports ?? []) if (bundle[dep]) seen.add(dep)
	}
	return [...seen]
}

/**
 * Fail the build if a chunk statically reachable from one containing `entry` contains a module
 * whose id includes one of `forbidden`. Only static imports count: a dynamic import is the
 * fix, not the problem.
 */
function assertStaticClosureExcludes(ctx, bundle, entry, forbidden, hint) {
	for (const file of staticClosure(ctx, bundle, entry, hint)) {
		const hit = idsOf(bundle[file]).find((id) => forbidden.some((f) => id.includes(f)))
		if (hit) ctx.error(`${entry} statically loads ${hit}; import it lazily (see ${hint})`)
	}
}

const isClientBuild = (bundle) =>
	Object.keys(bundle).some((file) => file.startsWith('_app/immutable/'))

/**
 * Fail the build if a public app URL statically loads more than a raw app needs.
 *
 * These pages also serve raw apps, which only need a small shell around their bundle's
 * iframe, and the page shows nothing until its static imports have loaded. One static
 * import of AppPreview (or of anything reaching monaco) makes every public app page
 * preload ~650 chunks; one of the generated client, `$lib/stores` or `$lib/utils` drags
 * in most of the app shell. The root layout wraps these pages, so it must not import
 * app.css either. See loadAppPreview.ts and publicAppApi.ts.
 */
function assertLeanPublicAppRoutes() {
	// Route directories, so +page.js counts as well as +page.svelte.
	const routes = [
		'/src/routes/public/[workspace]/[...secret]/',
		'/src/routes/a/[...path=itemPath]/'
	]
	const forbidden = [
		'/src/lib/components/apps/editor/AppPreview.svelte',
		'/node_modules/monaco-editor/',
		'/src/lib/assets/app.css',
		'/src/lib/gen/services.gen.ts',
		'/src/lib/stores.ts',
		'/src/lib/utils.ts',
		'/src/lib/components/Login.svelte',
		'/node_modules/@melt-ui/'
	]
	return {
		name: 'wm-assert-lean-public-app-routes',
		generateBundle(_options, bundle) {
			if (!isClientBuild(bundle)) return
			for (const route of [...routes, '/src/routes/+layout.svelte']) {
				assertStaticClosureExcludes(this, bundle, route, forbidden, 'publicAppApi.ts')
			}
		}
	}
}

/**
 * Fail the build if the app shell or the home page statically loads monaco.
 *
 * The layouts below wrap every page, so what they import statically is downloaded before
 * any page renders, and the home page is where most sessions land; monaco is several MB.
 * Editors, drawers and modals that reach it are dynamic imports mounted on first use (see
 * the `(logged)` layout).
 */
function assertMonacoFreeAppShell() {
	const entries = [
		'/src/routes/+layout.svelte',
		'/src/routes/(root)/+layout.svelte',
		'/src/routes/(root)/(logged)/+layout.svelte',
		'/src/routes/(root)/(logged)/+page.svelte'
	]
	const forbidden = ['/node_modules/monaco-editor/', '/node_modules/@codingame/monaco-vscode-']
	return {
		name: 'wm-assert-monaco-free-app-shell',
		generateBundle(_options, bundle) {
			if (!isClientBuild(bundle)) return
			for (const entry of entries) {
				assertStaticClosureExcludes(this, bundle, entry, forbidden, 'the (logged) layout')
			}
		}
	}
}

/**
 * Fail the build if the app shell or the home page statically loads the AI chat engine or the
 * provider SDKs.
 *
 * Everything those entries import statically loads and evaluates before the first page renders,
 * and the engine alone is over a megabyte. The shell reaches it only from a click: through
 * `sessionRuntimeRegistry` and `aiClientWorkspace`, which stand in for the modules that would pull
 * it in.
 */
function assertAiEngineFreeAppShell() {
	const entries = [
		'/src/routes/+layout.svelte',
		'/src/routes/(root)/+layout.svelte',
		'/src/routes/(root)/(logged)/+layout.svelte',
		'/src/routes/(root)/(logged)/+page.svelte'
	]
	const forbidden = [
		'/src/lib/components/copilot/chat/AIChatManager.svelte.ts',
		'/node_modules/openai/',
		'/node_modules/@anthropic-ai/sdk/'
	]
	return {
		name: 'wm-assert-ai-engine-free-app-shell',
		generateBundle(_options, bundle) {
			if (!isClientBuild(bundle)) return
			for (const entry of entries) {
				assertStaticClosureExcludes(
					this,
					bundle,
					entry,
					forbidden,
					'sessionRuntimeRegistry.svelte.ts'
				)
			}
		}
	}
}

const SHELL_ENTRIES = ['/src/routes/+layout.svelte', '/src/routes/(root)/+layout.svelte']
const HOME_ENTRIES = [
	...SHELL_ENTRIES,
	'/src/routes/(root)/(logged)/+layout.svelte',
	'/src/routes/(root)/(logged)/+page.svelte'
]

const staticClosures = (ctx, bundle, entries, hint) => [
	...new Set(entries.flatMap((entry) => staticClosure(ctx, bundle, entry, hint)))
]

/** Lists the files Home loads, largest first, for `preloadHome.ts` to fetch ahead of it. */
function emitHomeFiles() {
	let ssr = false
	return {
		name: 'wm-home-files',
		configResolved(config) {
			ssr = !!config.build.ssr
		},
		generateBundle(_options, bundle) {
			if (ssr || !isClientBuild(bundle)) return
			const js = staticClosures(this, bundle, HOME_ENTRIES, 'HOME_ENTRIES')
			const css = new Set(js.flatMap((f) => [...(bundle[f].viteMetadata?.importedCss ?? [])]))
			const size = (f) => (bundle[f]?.code ?? bundle[f]?.source ?? '').length
			this.emitFile({
				type: 'asset',
				fileName: '_app/home-files.json',
				source: JSON.stringify([...css, ...js].sort((a, b) => size(b) - size(a)))
			})
		}
	}
}

/**
 * Fail the build if Home or a page on the way to it statically loads more than its budget.
 *
 * Every session starts on them, and all of it downloads before the page is usable. Growth
 * comes one import at a time, so no single change looks like the cause. When this fails, load what
 * was added on first use (`lazyModule`); raise a budget only for code the first render needs.
 */
function assertPageWeight() {
	const budgets = [
		{
			page: 'Home',
			entries: HOME_ENTRIES,
			maxFiles: 260,
			maxKB: 2900
		},
		{
			page: 'Login',
			entries: [
				...SHELL_ENTRIES,
				'/src/routes/(root)/(logged)/user/(user)/+layout@(root).svelte',
				'/src/routes/(root)/(logged)/user/(user)/login/+page.svelte'
			],
			maxFiles: 35,
			maxKB: 900
		},
		{
			page: 'The workspace picker',
			entries: [
				...SHELL_ENTRIES,
				'/src/routes/(root)/(logged)/user/(user)/+layout@(root).svelte',
				'/src/routes/(root)/(logged)/user/(user)/workspaces/+page.svelte'
			],
			maxFiles: 170,
			maxKB: 2500
		}
	]
	let ssr = false
	return {
		name: 'wm-assert-page-weight',
		configResolved(config) {
			ssr = !!config.build.ssr
		},
		generateBundle(_options, bundle) {
			// The server build emits browser assets too, so isClientBuild does not tell it apart.
			if (ssr || !isClientBuild(bundle)) return
			for (const { page, entries, maxFiles, maxKB } of budgets) {
				const files = staticClosures(this, bundle, entries, 'assertPageWeight')
				const bytes = (file) => Buffer.byteLength(bundle[file].code)
				const kB = Math.round(files.reduce((sum, file) => sum + bytes(file), 0) / 1000)
				const measured = `${page} statically loads ${files.length} files, ${kB} kB before compression`
				if (files.length <= maxFiles && kB <= maxKB) {
					this.info(`${measured} (budget: ${maxFiles} files, ${maxKB} kB)`)
					continue
				}
				const largest = files
					.sort((a, b) => bytes(b) - bytes(a))
					.slice(0, 15)
					.map((file) => {
						const own = idsOf(bundle[file]).map((id) => id.split(/\/(?:src|node_modules)\//).pop())
						const more = own.length > 3 ? `, +${own.length - 3} more` : ''
						return `  ${Math.round(bytes(file) / 1000)} kB  ${own.slice(0, 3).join(', ')}${more}`
					})
				this.error(
					`${measured}, over its budget of ${maxFiles} files and ${maxKB} kB. Load what was added on first use, see assertPageWeight in vite.config.js. Largest files:\n${largest.join('\n')}`
				)
			}
		}
	}
}

/**
 * zod's `sideEffects: false` lets the bundler drop the module whose top-level config(en()) installs
 * its English messages, which turns every default message into "Invalid input" in production builds
 * only. The entry module needs the flag too, or the bundler never walks from it into that module.
 * zod 4.5 registers the locale itself, so this can go on that upgrade.
 */
function keepZodLocale() {
	return {
		name: 'wm-keep-zod-locale',
		transform(code, id) {
			if (/\/zod\/(index|v4\/classic\/external)\.js$/.test(id)) {
				return { code, moduleSideEffects: true }
			}
		}
	}
}

/**
 * Fail the build if zod's English messages were tree-shaken out of the client bundle (see
 * keepZodLocale). Only a production bundle can lose them, so a dev server or a unit test passes
 * either way.
 */
function assertZodMessagesKept() {
	// The server pass leaves zod external, so none of its chunks hold the messages.
	// isClientBuild can't skip that pass: it also writes under _app/immutable/, so every build would fail.
	let ssr = false
	return {
		name: 'wm-assert-zod-messages-kept',
		configResolved(config) {
			ssr = !!config.build.ssr
		},
		generateBundle(_options, bundle) {
			if (ssr) return
			const kept = Object.values(bundle).some(
				(c) => c.type === 'chunk' && c.code.includes('Too big: expected')
			)
			if (!kept) {
				this.error(
					'No chunk holds zod\'s English messages, so every zod error would read "Invalid input". See keepZodLocale.'
				)
			}
		}
	}
}

const remoteUrl =
	process.env.REMOTE ??
	(process.env.BACKEND_PORT
		? `http://localhost:${process.env.BACKEND_PORT}`
		: 'https://app.windmill.dev/')

// Browsers scope cookies by host, not port, so dev servers sharing a host (one per
// worktree) would share one `token` and each login would sign the others out. The session
// is stored under a name tied to its backend and forwarded as `token`, the name the backend
// reads. ISOLATE_DEV_AUTH=0 keeps the shared `token` for tools reading it across instances.
const isolateDevAuth = process.env.ISOLATE_DEV_AUTH !== '0'
const authCookie = `token_${new URL(remoteUrl).host.replace(/\W/g, '_')}`

// Isolated cookies are host-only: `Domain=localhost` is rejected when the dev server is
// reached as 127.0.0.1 or over the network.
const cookieDomain = isolateDevAuth ? '' : 'localhost'
// The readable hint the backend mirrors from the session cookie (session_hint.rs), renamed
// with it so that one worktree's login does not stand for another's session.
const sessionHintCookie = isolateDevAuth ? `${authCookie}_hint` : 'wm_session'

// `changeOrigin` rewrites Host to the backend's, so pass on the host the browser addressed:
// over plain http to a LAN or Tailscale address there is no Sec-Fetch-Site, and the backend's
// cross-site check (request_site.rs) then matches Origin against the hosts it can see.
function forwardHost(proxy) {
	proxy.on('proxyReq', (proxyReq, req) => {
		if (req.headers.host && !req.headers['x-forwarded-host'])
			proxyReq.setHeader('x-forwarded-host', req.headers.host)
	})
}

function configureApiProxy(proxy) {
	forwardHost(proxy)
	isolateAuthCookie(proxy)
}

function isolateAuthCookie(proxy) {
	if (!isolateDevAuth) return
	proxy.on('proxyReq', (proxyReq, req) => {
		const kept = []
		let session
		for (const cookie of (req.headers.cookie ?? '').split(/;\s*/)) {
			if (cookie.startsWith(`${authCookie}=`)) session = cookie.slice(authCookie.length + 1)
			else if (cookie && !cookie.startsWith('token=')) kept.push(cookie)
		}
		if (session !== undefined) kept.push(`token=${session}`)
		if (kept.length) proxyReq.setHeader('cookie', kept.join('; '))
		else proxyReq.removeHeader('cookie')
	})
	proxy.on('proxyRes', (proxyRes) => {
		const setCookie = proxyRes.headers['set-cookie']
		if (setCookie) {
			proxyRes.headers['set-cookie'] = setCookie.map((c) =>
				c.replace(/^token=/, `${authCookie}=`).replace(/^wm_session=/, `${sessionHintCookie}=`)
			)
		}
	})
}

// Cross-origin isolation headers, scoped to mirror the production predicate —
// see `needs_cross_origin_isolation` in backend/windmill-api/src/static_assets.rs
// for why only opted-in public apps get them.
// `enforce: 'pre'` so these headers are set before SvelteKit's sirv static
// handler serves `static/` files and ends the response without calling next().
function needsCrossOriginIsolation(url) {
	const [path, query = ''] = url.split('?')
	return (
		(path.startsWith('/public/') || path.startsWith('/a/')) &&
		new URLSearchParams(query).has('wm_coep')
	)
}

// Normalized like the static server resolves it, so `//ui_builder/...` or an
// encoded name can't reach the file without the header.
function isPreviewShell(url) {
	let path = url.split('?')[0]
	try {
		path = decodeURIComponent(path)
	} catch {}
	path = path.replace(/\/+/g, '/')
	return path === '/ui_builder/app-preview.html'
}

let plugin = {
	name: 'configure-response-headers',
	enforce: 'pre',
	configureServer: (server) => {
		// Node closes an idle keep-alive socket after 5s, while a Go reverse proxy in front of
		// the dev server (`tailscale serve`) keeps idle upstream connections for 90s. A request
		// sent on a socket Node is closing comes back as a 502 with no body, which breaks the
		// module graph after any pause of a few seconds. Outlive the proxy's idle timeout.
		if (server.httpServer) {
			server.httpServer.keepAliveTimeout = 120_000
			server.httpServer.headersTimeout = 121_000
		}
		server.middlewares.use((req, res, next) => {
			if (needsCrossOriginIsolation(req.url ?? '')) {
				res.setHeader('Cross-Origin-Opener-Policy', 'same-origin')
				res.setHeader('Cross-Origin-Embedder-Policy', 'require-corp')
			}
			// Mirrors `static_assets.rs`. Set before the static handler and the :4000
			// proxy fallback alike, so both paths serve the shell sandboxed.
			if (isPreviewShell(req.url ?? '')) {
				res.setHeader(
					'Content-Security-Policy',
					'sandbox allow-scripts allow-forms allow-popups allow-popups-to-escape-sandbox allow-downloads allow-modals allow-top-navigation'
				)
			}
			// CORP on everything so dev assets stay loadable as subresources of
			// isolated documents on other dev origins (e.g. 127.0.0.1 vs localhost).
			res.setHeader('Cross-Origin-Resource-Policy', 'cross-origin')
			next()
		})
	}
}

/** @type {import('vite').UserConfig} */
const config = {
	server: {
		https: process.env.HTTPS === 'true',
		allowedHosts: [
			'localhost',
			'127.0.0.1',
			'0.0.0.0',
			'rubendev.wimill.xyz',
			'windmill.xyz',
			'app.windmill.xyz',
			'public.windmill.xyz'
		],
		port: parseInt(process.env.FRONTEND_PORT) || 3000,
		// `npm run check:fast` rewrites .fast-check/tsconfig.json on every run, and vite answers a
		// tsconfig change by clearing its transform cache and full-reloading every open tab.
		watch: { ignored: ['**/.fast-check/**'] },
		// Transform the app shell's module graph at startup rather than on the first page
		// load, which otherwise sits on the loading screen for ~15s (Tailwind's full content
		// scan for app.css alone takes several seconds).
		warmup: {
			clientFiles: [
				'./src/lib/assets/app.css',
				'./src/routes/+layout.svelte',
				'./src/routes/(root)/+layout.svelte',
				'./src/routes/(root)/(logged)/+layout.svelte',
				'./src/routes/(root)/(logged)/+page.svelte'
			]
		},
		cors: { origin: '*' },
		// The `windmill-chat` and `windmill-utils-internal` aliases (svelte.config.js) live
		// outside the frontend root.
		fs: {
			allow: [
				searchForWorkspaceRoot(process.cwd()),
				fileURLToPath(new URL('../chat-sdk', import.meta.url)),
				fileURLToPath(new URL('../cli/windmill-utils-internal', import.meta.url))
			]
		},
		proxy: {
			'^/\\.well-known/.*': {
				target: remoteUrl,
				changeOrigin: true,
				cookieDomainRewrite: cookieDomain,
				configure: configureApiProxy
			},
			'^/api/w/[^/]+/s3_proxy/.*': {
				target: remoteUrl,
				changeOrigin: false, // Important for signature to be correct
				cookieDomainRewrite: cookieDomain,
				configure: (proxy, options) => {
					isolateAuthCookie(proxy)
					proxy.on('proxyReq', (proxyReq, req, res) => {
						// Prevent collapsing slashes during URL normalization
						const originalPath = req.url

						proxyReq.path = originalPath
					})
				}
			},
			'^/api/.*': {
				target: remoteUrl,
				changeOrigin: true,
				cookieDomainRewrite: cookieDomain,
				configure: configureApiProxy
			},
			'^/ws/.*': {
				target: process.env.REMOTE_LSP ?? process.env.REMOTE_EXTRA ?? 'https://app.windmill.dev',
				changeOrigin: true,
				ws: true
			},
			'^/ws_mp/.*': {
				target: process.env.REMOTE_MP ?? process.env.REMOTE_EXTRA ?? 'https://app.windmill.dev',
				changeOrigin: true,
				ws: true
			},
			'^/ws_debug/.*': {
				target: process.env.REMOTE_DEBUG ?? process.env.REMOTE_EXTRA ?? 'https://app.windmill.dev',
				changeOrigin: true,
				ws: true
			},
			...(uiBuilderStaticPresent
				? {}
				: {
						'^/ui_builder/.*': {
							target: 'http://localhost:4000',
							changeOrigin: true,
							headers: {
								'Cross-Origin-Resource-Policy': 'cross-origin'
							}
						}
					})
		}
	},
	preview: { port: 3001 },
	plugins: [
		// Only the dev proxy renames the hint: a build reads the name the backend sets.
		{
			name: 'wm-session-hint-cookie',
			config: (_, { command }) => ({
				define: {
					__WM_SESSION_HINT__: JSON.stringify(
						command === 'serve' ? sessionHintCookie : 'wm_session'
					)
				}
			})
		},
		sveltekit(),
		...(process.env.HTTPS === 'true' ? [mkcert()] : []),
		plugin,
		assertAcyclicChunks(),
		preloadWithoutLinkScan(),
		assertLeanPublicAppRoutes(),
		assertMonacoFreeAppShell(),
		assertAiEngineFreeAppShell(),
		assertPageWeight(),
		emitHomeFiles(),
		keepZodLocale(),
		assertZodMessagesKept()
	],
	define: { '__pkg__.version': JSON.stringify(version) },
	optimizeDeps: {
		include: ['highlight.js', 'highlight.js/lib/core', 'monaco-vim'],
		exclude: [
			'@codingame/monaco-vscode-standalone-typescript-language-features',
			'@codingame/monaco-vscode-standalone-languages',
			'windmill-client'
		]
	},
	worker: { format: 'es' },
	resolve: {
		alias: {
			path: 'path-browserify',
			'monaco-editor/esm/vs/editor/contrib/hover/browser/hover':
				'monaco-editor/esm/vs/editor/contrib/hover/browser/hoverContribution'
		},
		dedupe: ['vscode', 'monaco-editor']
	},
	assetsInclude: ['**/*.wasm'],
	build: {
		rollupOptions: {
			output: {
				// src/lib/gen is a self-contained generated client and a leaf of the module
				// graph. Left alone the bundler splits it — index.ts in one chunk, the
				// 12k-line schemas.gen.ts in another beside app code that imports back —
				// which makes the *chunk* graph cyclic where the module graph is not, and
				// modules then evaluate against uninitialized bindings. See
				// docs/frontend-import-cycles.md.
				// The client's config is split out for the public app routes, which set the
				// credential without loading the client. It imports nothing at runtime, so
				// its chunk cannot be part of a cycle.
				advancedChunks: {
					groups: [
						{
							name: 'gen-config',
							test: /[\\/]src[\\/]lib[\\/]gen[\\/]core[\\/]OpenAPI\.ts$/,
							priority: 11
						},
						// Imported by the generated client and by the public app routes alike, and
						// importing nothing: left alone they land in a chunk those routes may not load.
						{
							name: 'url-helpers',
							test: /[\\/]src[\\/]lib[\\/](apiPathParams|navigationTarget)\.ts$/,
							priority: 11
						},
						{ name: 'gen', test: /[\\/]src[\\/]lib[\\/]gen[\\/]/, priority: 10 },
						...chunkLayers()
					]
				}
			}
		}
	},
	test: {
		expect: { requireAssertions: true },
		projects: [
			{
				extends: './vite.config.js',
				test: {
					name: 'server',
					environment: 'node',
					include: ['src/**/*.{test,spec}.{js,ts}'],
					exclude: ['src/**/*.svelte.{test,spec}.{js,ts}', 'src/**/*.dom.{test,spec}.{js,ts}'],
					setupFiles: ['src/lib/test-setup.ts']
				}
			},
			{
				// `*.dom.test.ts` — for the pure DOM utilities (snapshot serialization,
				// replay sanitization) whose contracts can only be asserted against a
				// real document.
				extends: './vite.config.js',
				// Svelte's client build, so a test can mount a component.
				resolve: { conditions: ['browser'] },
				test: {
					name: 'dom',
					environment: 'jsdom',
					include: ['src/**/*.dom.{test,spec}.{js,ts}'],
					setupFiles: ['src/lib/dom-test-setup.ts']
				}
			}
		]
	}
}

export default config
