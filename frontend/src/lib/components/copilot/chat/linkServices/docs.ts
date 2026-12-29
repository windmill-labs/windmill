// Docs and knowledge
import { noun, pageTitle, segmentAfter, segments, slugTitle } from './helpers'
import type { Service } from './types'

export const docServices: Service[] = [
	{
		name: 'Notion',
		hosts: ['notion.so', '*.notion.site'],
		faviconHost: 'notion.so',
		routes: [
			{
				path: ':first/:page?',
				card: ({ params, url, subdomain }) => {
					const workspace = url.hostname.endsWith('.notion.site')
						? subdomain
						: params.page
							? params.first
							: undefined
					const page = params.page ?? params.first!
					return {
						icon: 'page',
						context: workspace ? `Notion · ${workspace}` : 'Notion',
						title: slugTitle(page.replace(/-?[0-9a-f]{32}$/i, '')) ?? 'Notion page'
					}
				}
			}
		]
	},
	{
		name: 'GitBook',
		hosts: ['*.gitbook.io', 'app.gitbook.com'],
		faviconHost: 'gitbook.com',
		routes: [
			{ path: 'o/:org/s/:space', card: noun('document', 'GitBook', 'GitBook space') },
			{
				// Published docs are public and titled `Page | Space`.
				path: ':first?',
				card: ({ url, subdomain, preview }) => {
					if (!url.hostname.endsWith('.gitbook.io')) return undefined
					const title = pageTitle(preview, / \| [^|]+$/)
					return {
						icon: 'page',
						context: `GitBook · ${subdomain}`,
						title: title ?? slugTitle(segments(url).at(-1)) ?? 'GitBook page',
						description: title ? preview.description : undefined
					}
				}
			}
		]
	},
	{
		name: 'ReadMe',
		hosts: ['*.readme.io'],
		faviconHost: 'readme.com',
		routes: [
			{
				path: ':section/:slug',
				card: ({ params, subdomain }) =>
					['docs', 'reference', 'recipes', 'changelog'].includes(params.section!)
						? {
								icon: 'page',
								context: `ReadMe · ${subdomain}`,
								title: slugTitle(params.slug) ?? 'ReadMe page'
							}
						: undefined
			}
		]
	},
	{
		name: 'Contentful',
		hosts: ['app.contentful.com'],
		routes: [
			{
				path: 'spaces/:space',
				card: ({ url }) => {
					const env = segmentAfter(url, 'environments')
					const context = env && env !== 'master' ? `Contentful · ${env}` : 'Contentful'
					const contentType = segmentAfter(url, 'content_types')
					if (segmentAfter(url, 'entries'))
						return { icon: 'record', context, title: 'Contentful entry' }
					if (segmentAfter(url, 'assets'))
						return { icon: 'image', context, title: 'Contentful asset' }
					if (contentType)
						return { icon: 'record', context, title: contentType, detail: 'Content type' }
					return undefined
				}
			}
		]
	},
	{
		name: 'Webflow',
		hosts: ['webflow.com'],
		routes: [
			{
				path: 'design/:site',
				card: ({ params }) => ({ icon: 'page', context: 'Webflow', title: params.site })
			},
			{
				path: 'dashboard/sites/:site',
				card: ({ params }) => ({ icon: 'page', context: 'Webflow', title: params.site })
			}
		]
	}
]
