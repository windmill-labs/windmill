import type { Plugin } from 'svelte-exmarkdown'
import { gfmPlugin } from 'svelte-exmarkdown/gfm'
import rehypeRaw from 'rehype-raw'
import rehypeSanitize from 'rehype-sanitize'
import { rehypeGithubAlerts } from 'rehype-github-alerts'
import type { Element, Root } from 'hast'
import { visit } from 'unist-util-visit'
import MarkdownCodeBlock from './MarkdownCodeBlock.svelte'
import {
	actingLinkTarget,
	DROPPED_IMAGE_TEXT,
	isActingInstanceApiUrl,
	srcsetHasActingApiUrl
} from '$lib/instanceApiUrl'

/** hast names of the attributes the browser fetches on render. `href` counts only off `<a>`. */
const FETCHED = ['src', 'poster', 'data', 'background', 'href', 'xLinkHref']

/** Drops subresource addresses of API routes that act on a GET (see `instanceApiUrl.ts`). An
 * image whose address is dropped is replaced by a note saying so, and a link to such a route
 * goes where `actingLinkTarget` says. */
function rehypeNoActingApiSubresources() {
	return (tree: Root) => {
		if (typeof window === 'undefined') return
		const base = window.location.href
		visit(tree, 'element', (node: Element) => {
			const props = node.properties
			let dropped = false
			const isLink = node.tagName === 'a' || node.tagName === 'area'
			const href = props.href
			if (isLink && typeof href === 'string' && isActingInstanceApiUrl(href, base)) {
				const target = actingLinkTarget(href, base)
				if (target.href === undefined) {
					delete props.href
					props.title = target.title
				} else {
					props.href = target.href
					if (target.reload) props['data-sveltekit-reload'] = ''
				}
			}
			for (const name of FETCHED) {
				if (name === 'href' && isLink) continue
				const value = props[name]
				if (typeof value === 'string' && isActingInstanceApiUrl(value, base)) {
					delete props[name]
					dropped = true
				}
			}
			const srcSet = props.srcSet
			const srcSetText = Array.isArray(srcSet) ? srcSet.join(', ') : srcSet
			if (typeof srcSetText === 'string' && srcsetHasActingApiUrl(srcSetText, base)) {
				delete props.srcSet
				dropped = true
			}
			if (dropped && node.tagName === 'img') {
				node.tagName = 'span'
				node.properties = { className: ['text-xs', 'text-hint'] }
				node.children = [{ type: 'text', value: DROPPED_IMAGE_TEXT }]
			}
		})
	}
}

/**
 * Shared plugin chain for rendering user-supplied Markdown (script/flow/resource
 * descriptions, flow-graph notes, the App "Markdown" component, ...).
 *
 * Order matters and is security-sensitive:
 *  1. `gfmPlugin`          — GitHub-flavored Markdown.
 *  2. `rehypeRaw`          — re-parses embedded raw HTML into live hast nodes.
 *  3. `rehypeSanitize`     — strips dangerous nodes (`<script>`, `<iframe>`,
 *                            `<svg><script>`, `on*` handlers, `javascript:` URLs)
 *                            from the raw-parsed tree. Without this stage the raw
 *                            HTML reaches the DOM and executes (stored XSS).
 *  4. `rehypeNoActingApiSubresources` — drops image and other subresource
 *                            addresses, and link targets, of this instance's API
 *                            routes that act on a GET, which the viewer's browser
 *                            would request with their session.
 *  5. `rehypeGithubAlerts` — runs AFTER sanitize so the trusted alert markup it
 *                            injects (including inline SVG icons) is preserved
 *                            without having to allowlist SVG for user input.
 *
 * The `pre` renderer gives fenced code blocks syntax highlighting, a copy
 * button, and a subtle scrollbar everywhere this chain is used. It reads the
 * `language-*` class rehypeSanitize preserves on `<code>`; it highlights code as
 * escaped text and never renders mermaid on untrusted input (chat opts in).
 *
 * Any Markdown sink that renders user input MUST use this chain rather than
 * assembling its own `rehypeRaw` pipeline.
 */
export const markdownPlugins: Plugin[] = [
	gfmPlugin(),
	{ rehypePlugin: [rehypeRaw] },
	{ rehypePlugin: [rehypeSanitize] },
	{ rehypePlugin: [rehypeNoActingApiSubresources] },
	{ rehypePlugin: [rehypeGithubAlerts] },
	{ renderer: { pre: MarkdownCodeBlock } }
]
