// Forms, scheduling, signatures and identity
import { isNumber, noun, slugTitle } from './helpers'
import type { Service } from './types'

// Calendly's own pages share the `/:user/:event` shape of booking links.
const CALENDLY_PAGES = new Set(
	(
		'app event_types integrations pricing about blog resources login signup features ' +
		'solutions enterprise customers help legal privacy security teams download careers contact ' +
		'partners platform scheduling reschedulings cancellations invitees s es fr de pt it ja nl'
	).split(' ')
)

export const formServices: Service[] = [
	{
		name: 'Typeform',
		hosts: ['*.typeform.com'],
		faviconHost: 'typeform.com',
		routes: [
			{
				path: 'to/:id',
				card: ({ subdomain }) => ({
					icon: 'form',
					context: ['form', 'admin'].includes(subdomain) ? 'Typeform' : `Typeform · ${subdomain}`,
					title: 'Typeform form'
				})
			},
			{ path: 'form/:id', card: noun('form', 'Typeform', 'Typeform form') }
		]
	},
	{
		name: 'Jotform',
		hosts: ['jotform.com', 'form.jotform.com'],
		routes: [
			{ path: 'build/:id', card: noun('form', 'Jotform', 'Jotform form') },
			{
				path: ':id',
				card: ({ params }) =>
					isNumber(params.id) && params.id.length >= 10
						? { icon: 'form', context: 'Jotform', title: 'Jotform form' }
						: undefined
			}
		]
	},
	{
		name: 'Formstack',
		hosts: ['*.formstack.com'],
		faviconHost: 'formstack.com',
		routes: [
			{
				path: 'forms/:slug',
				card: ({ params, subdomain }) => ({
					icon: 'form',
					context: `Formstack · ${subdomain}`,
					title: slugTitle(params.slug) ?? 'Formstack form'
				})
			}
		]
	},
	{
		name: 'Calendly',
		hosts: ['calendly.com'],
		routes: [
			{ path: 'd/:id', card: noun('calendar', 'Calendly', 'Booking link') },
			{
				path: ':user/:event?',
				card: ({ params }) => {
					if (CALENDLY_PAGES.has(params.user!)) return undefined
					return params.event
						? {
								icon: 'calendar',
								context: `Calendly · ${params.user}`,
								title: slugTitle(params.event) ?? 'Event'
							}
						: {
								icon: 'user',
								context: 'Calendly',
								title: slugTitle(params.user) ?? params.user,
								detail: 'Booking page'
							}
				}
			}
		]
	},
	{
		name: 'DocuSign',
		hosts: ['app.docusign.com', 'apps.docusign.com'],
		faviconHost: 'docusign.com',
		routes: [
			{ path: 'documents/details/:id', card: noun('document', 'DocuSign', 'DocuSign envelope') },
			{
				path: 'send/documents/details/:id',
				card: noun('document', 'DocuSign', 'DocuSign envelope')
			}
		]
	},
	{
		name: 'PandaDoc',
		hosts: ['app.pandadoc.com'],
		routes: [
			{
				path: 'a',
				card: ({ url }) =>
					/^#\/document(?:s|\/v\d+\/editor)\/\w+/.test(url.hash)
						? { icon: 'document', context: 'PandaDoc', title: 'PandaDoc document' }
						: undefined
			}
		]
	},
	{
		name: 'Okta',
		hosts: ['*.okta.com', '*.oktapreview.com', '*.okta-emea.com'],
		faviconHost: 'okta.com',
		routes: [
			{
				path: 'admin/user/profile/view/:id',
				card: ({ subdomain }) => ({
					icon: 'user',
					context: `Okta · ${subdomain.replace(/-admin$/, '')}`,
					title: 'Okta user'
				})
			},
			{
				path: 'admin/app/:app/instance/:id',
				card: ({ params, subdomain }) => ({
					icon: 'package',
					context: `Okta · ${subdomain.replace(/-admin$/, '')}`,
					title: 'Okta app',
					detail: params.app
				})
			},
			{
				// Group pages are `/admin/group/<id>` or `/admin/<id>`; group ids start with `00g`.
				path: 'admin/:first/:second?',
				card: ({ params, subdomain }) =>
					(params.first === 'group' ? params.second : params.first)?.startsWith('00g')
						? {
								icon: 'user',
								context: `Okta · ${subdomain.replace(/-admin$/, '')}`,
								title: 'Okta group'
							}
						: undefined
			}
		]
	}
]
