/**
 * Link cards for known services. To add a service, pick its category file and add one `Service`
 * entry: its `hosts` (`*.` for customer subdomains, then also a `faviconHost`) and `routes`, each
 * a path pattern and a card. Add a row for its URL format to the matching `describe.each` group in
 * `linkServices.test.ts`. Build the card from the URL; read `preview` only where the page is
 * public and its title is specific to that page, since most item pages serve the server a login.
 */
import type { LinkPreview } from '../linkPreview'
import { chatServices } from './chat'
import { codeServices } from './code'
import { crmServices } from './crm'
import { docServices } from './docs'
import { fileServices } from './files'
import { formServices } from './forms'
import { monitoringServices } from './monitoring'
import { paymentServices } from './payments'
import { projectServices } from './projects'
import { socialServices } from './social'
import type { RouteContext, Service, ServicePreview } from './types'

export type { Route, RouteContext, Service, ServiceIcon, ServicePreview } from './types'
export { pageTitle, slugTitle } from './helpers'

export const SERVICES: Service[] = [
	...codeServices,
	...monitoringServices,
	...projectServices,
	...docServices,
	...chatServices,
	...fileServices,
	...crmServices,
	...paymentServices,
	...formServices,
	...socialServices
]

function bareHost(host: string): string {
	return host.toLowerCase().replace(/^www\./, '')
}

function hostMatches(pattern: string, host: string): boolean {
	const p = bareHost(pattern)
	return p.startsWith('*.') ? host.endsWith(p.slice(1)) && host !== p.slice(2) : host === p
}

function serviceFor(host: string): Service | undefined {
	const bare = bareHost(host)
	return SERVICES.find((s) => s.hosts.some((h) => hostMatches(h, bare)))
}

/** The domain to ask the favicon service for, for a host of a known service. */
export function serviceFaviconHost(host: string): string | undefined {
	return serviceFor(host)?.faviconHost
}

function matchPath(pattern: string, parts: string[]): RouteContext['params'] | undefined {
	const params: RouteContext['params'] = {}
	const words = pattern.split('/').filter(Boolean)
	for (let i = 0; i < words.length; i++) {
		const word = words[i]
		const part = parts[i]
		if (word.startsWith(':')) {
			const optional = word.endsWith('?')
			const name = word.slice(1, optional ? -1 : undefined)
			if (part === undefined && !optional) return undefined
			params[name] = part
		} else if (word !== part) {
			return undefined
		}
	}
	return params
}

/** The card for a link to a known service, or undefined to show the page's own preview. */
export function servicePreview(href: string, preview: LinkPreview): ServicePreview | undefined {
	let url: URL
	try {
		url = new URL(href)
	} catch {
		return undefined
	}
	// Routes read the host too, so `www.` comes off for them as well as for the match.
	url.hostname = url.hostname.replace(/^www\./, '')
	const service = serviceFor(url.hostname)
	if (!service) return undefined
	const parts = url.pathname
		.split('/')
		.filter(Boolean)
		.map((p) => {
			try {
				return decodeURIComponent(p)
			} catch {
				return p
			}
		})
	const subdomain = url.hostname.split('.')[0]
	for (const route of service.routes) {
		const params = matchPath(route.path, parts)
		const card = params && route.card({ params, url, subdomain, preview })
		if (card) return card
	}
	return undefined
}
