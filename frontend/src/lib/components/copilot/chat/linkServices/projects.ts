// Projects and tasks
import { isNumber, noun, segmentAfter, segments, slugTitle } from './helpers'
import type { RouteContext, Service, ServicePreview } from './types'

function asanaCard({ url }: RouteContext): ServicePreview | undefined {
	const parts = segments(url)
	// `/0/<project>/<task>` is the older format, `/1/<workspace>/project/<p>/task/<t>` the newer.
	const v0 = parts[0] === '0' && isNumber(parts[1])
	const task = v0 ? (isNumber(parts[2]) ? parts[2] : undefined) : segmentAfter(url, 'task')
	if (isNumber(task)) return { icon: 'task', context: 'Asana', title: 'Asana task' }
	if (v0 || isNumber(segmentAfter(url, 'project')))
		return { icon: 'project', context: 'Asana', title: 'Asana project' }
	return undefined
}

export const projectServices: Service[] = [
	{
		name: 'Linear',
		hosts: ['linear.app'],
		routes: [
			{
				path: ':workspace/issue/:key/:slug?',
				card: ({ params }) => ({
					icon: 'issue',
					context: `Linear · ${params.workspace}`,
					ref: params.key!.toUpperCase(),
					title: slugTitle(params.slug)
				})
			},
			{
				path: ':workspace/project/:slug',
				card: ({ params }) => ({
					icon: 'project',
					context: `Linear · ${params.workspace}`,
					title: slugTitle(params.slug!.replace(/-[0-9a-f]{8,}$/i, ''))
				})
			}
		]
	},
	{
		name: 'Atlassian',
		hosts: ['*.atlassian.net'],
		faviconHost: 'atlassian.com',
		routes: [
			{
				path: 'browse/:key',
				card: ({ params, subdomain }) => ({
					icon: 'issue',
					context: `Jira · ${subdomain}`,
					ref: params.key,
					title: 'Jira issue'
				})
			},
			{
				path: 'jira',
				card: ({ url, subdomain }) => {
					const key = url.searchParams.get('selectedIssue')
					return key
						? { icon: 'issue', context: `Jira · ${subdomain}`, ref: key, title: 'Jira issue' }
						: undefined
				}
			},
			// Confluence shares Jira's host, under `/wiki`.
			{
				path: 'wiki/spaces/:space/pages/:id/:slug?',
				card: ({ params, subdomain }) => ({
					icon: 'page',
					context: `Confluence · ${subdomain}`,
					title: slugTitle(params.slug) ?? 'Confluence page'
				})
			},
			{
				path: 'wiki/spaces/:space/blog',
				card: ({ url, subdomain }) => {
					const last = segments(url).at(-1)
					return {
						icon: 'page',
						context: `Confluence · ${subdomain}`,
						title: (!isNumber(last) && slugTitle(last)) || 'Confluence blog post'
					}
				}
			},
			{ path: 'wiki/x/:tiny', card: noun('page', 'Confluence', 'Confluence page', true) },
			{
				path: 'wiki/spaces/:space',
				card: ({ params, subdomain }) => ({
					icon: 'folder',
					context: `Confluence · ${subdomain}`,
					title: `${params.space} space`
				})
			}
		]
	},
	{
		name: 'Asana',
		hosts: ['app.asana.com'],
		routes: [{ path: ':version', card: asanaCard }]
	},
	{
		name: 'ClickUp',
		hosts: ['app.clickup.com'],
		routes: [
			{
				// `/t/<task id>`, or `/t/<team id>/<custom id>` for a workspace's own task ids.
				path: 't/:id/:custom?',
				card: ({ params }) => ({
					icon: 'task',
					context: 'ClickUp',
					ref: params.custom,
					title: 'ClickUp task'
				})
			}
		]
	},
	{
		name: 'Trello',
		hosts: ['trello.com'],
		routes: [
			{
				// The slug starts with the card's number in its board: `12-fix-login`.
				path: 'c/:id/:slug?',
				card: ({ params }) => {
					const m = params.slug?.match(/^(\d+)-(.*)$/)
					return {
						icon: 'task',
						context: 'Trello',
						ref: m ? `#${m[1]}` : undefined,
						title: slugTitle(m ? m[2] : params.slug) ?? 'Trello card'
					}
				}
			},
			{
				path: 'b/:id/:slug?',
				card: ({ params }) => ({
					icon: 'board',
					context: 'Trello',
					title: slugTitle(params.slug) ?? 'Trello board'
				})
			}
		]
	},
	{
		name: 'monday.com',
		hosts: ['*.monday.com'],
		faviconHost: 'monday.com',
		routes: [
			{
				path: 'boards/:board/pulses/:item',
				card: noun('task', 'monday.com', 'monday.com item', true)
			},
			{ path: 'boards/:board', card: noun('board', 'monday.com', 'monday.com board', true) },
			{ path: 'docs/:id', card: noun('document', 'monday.com', 'monday.com doc', true) }
		]
	},
	{
		name: 'Miro',
		hosts: ['miro.com'],
		routes: [{ path: 'app/board/:id', card: noun('board', 'Miro', 'Miro board') }]
	},
	{
		name: 'Airtable',
		hosts: ['airtable.com'],
		routes: [
			{
				path: ':base',
				card: ({ params, url }) => {
					if (/^shr\w+$/.test(params.base!))
						return { icon: 'spreadsheet', context: 'Airtable', title: 'Shared Airtable view' }
					if (!/^app\w{14}$/.test(params.base!)) return undefined
					return segments(url).some((p) => /^rec\w{14}$/.test(p))
						? { icon: 'record', context: 'Airtable', title: 'Airtable record' }
						: { icon: 'spreadsheet', context: 'Airtable', title: 'Airtable base' }
				}
			}
		]
	},
	{
		name: 'Smartsheet',
		hosts: ['app.smartsheet.com'],
		routes: [{ path: 'sheets/:id', card: noun('spreadsheet', 'Smartsheet', 'Smartsheet sheet') }]
	},
	{
		name: 'Grist',
		hosts: ['docs.getgrist.com', '*.getgrist.com'],
		faviconHost: 'getgrist.com',
		routes: [
			{
				// `/<doc id>/<Document-name>`
				path: ':doc/:slug',
				card: ({ params }) =>
					/^[A-Za-z0-9]{12,}$/.test(params.doc!) && /[a-z]/i.test(params.slug!)
						? { icon: 'spreadsheet', context: 'Grist', title: slugTitle(params.slug) }
						: undefined
			}
		]
	}
]
