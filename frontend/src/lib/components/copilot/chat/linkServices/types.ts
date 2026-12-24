import type { LinkPreview } from '../linkPreview'

/** Icons a card can show beside its title; `LinkPreviewCard` maps each to a lucide icon. */
export type ServiceIcon =
	| 'pull'
	| 'issue'
	| 'discussion'
	| 'commit'
	| 'code'
	| 'file'
	| 'folder'
	| 'repo'
	| 'project'
	| 'page'
	| 'message'
	| 'channel'
	| 'design'
	| 'document'
	| 'spreadsheet'
	| 'presentation'
	| 'form'
	| 'video'
	| 'link'
	| 'task'
	| 'board'
	| 'ticket'
	| 'alert'
	| 'dashboard'
	| 'pipeline'
	| 'deploy'
	| 'server'
	| 'globe'
	| 'contact'
	| 'company'
	| 'deal'
	| 'payment'
	| 'order'
	| 'invoice'
	| 'calendar'
	| 'mail'
	| 'meeting'
	| 'music'
	| 'image'
	| 'package'
	| 'record'
	| 'user'

/** A link card for a known service, read from the URL and, where it is page-specific, the
 * page's Open Graph data. */
export type ServicePreview = {
	icon: ServiceIcon
	/** First line of the card: the repository, workspace or product. */
	context: string
	/** Shown muted after the title: `#123`, `WIN-42`, a short SHA, a branch. */
	ref?: string
	title?: string
	/** One line under the title: `by octocat`, `Mar 3, 2026`. */
	detail?: string
	description?: string
}

export type RouteContext = {
	/** The path's named segments, decoded; an optional segment that is absent is undefined. */
	params: Record<string, string | undefined>
	url: URL
	/** The first label of the host: the customer's workspace on `acme.slack.com`. */
	subdomain: string
	/** What the server fetched from the page. Many services serve it a login page or a generic
	 * card, so use it only where it is known to describe this exact page. */
	preview: LinkPreview
}

export type Route = {
	/**
	 * Path pattern, without leading slash: `:name` captures one segment, `:name?` an optional
	 * one, other words must match exactly. Extra trailing segments are allowed, so
	 * `:owner/:repo/pull/:n` also matches `/o/r/pull/1/files`.
	 */
	path: string
	card: (ctx: RouteContext) => ServicePreview | undefined
}

export type Service = {
	name: string
	/** `linear.app`, or `*.slack.com` for any subdomain. A leading `www.` is ignored on both. */
	hosts: string[]
	/** The domain the favicon service knows, when `hosts` are customers' own subdomains. */
	faviconHost?: string
	/** Tried in order; the first route that matches and returns a card wins. */
	routes: Route[]
}
