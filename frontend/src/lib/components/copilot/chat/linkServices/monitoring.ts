// Monitoring and hosting
import { isNumber, noun, own, segmentAfter, slugTitle } from './helpers'
import type { Service } from './types'

// Vercel's own pages share the `/:team/:project` shape of dashboard URLs.
const VERCEL_PAGES = new Set(
	(
		'docs blog guides templates changelog kb academy legal pricing customers integrations ' +
		'marketplace solutions products enterprise contact careers events home about new login ' +
		'signup account dashboard ai font geist design partners security oss help abuse press ship ' +
		'frameworks resources try v0 cli api sdk storage analytics features platform go teams ' +
		'import community startups brand trust support status'
	).split(' ')
)

const RENDER_KINDS: Record<string, string> = {
	web: 'Web service',
	static: 'Static site',
	worker: 'Background worker',
	cron: 'Cron job',
	cronjob: 'Cron job'
}

export const monitoringServices: Service[] = [
	{
		name: 'Sentry',
		hosts: ['sentry.io', '*.sentry.io'],
		faviconHost: 'sentry.io',
		routes: [
			{
				path: 'organizations/:org/issues/:id',
				card: ({ params }) =>
					isNumber(params.id)
						? { icon: 'alert', context: `Sentry · ${params.org}`, title: 'Sentry issue' }
						: undefined
			},
			{
				path: 'issues/:id',
				card: ({ params, url, subdomain }) =>
					isNumber(params.id) && url.hostname.endsWith('.sentry.io')
						? { icon: 'alert', context: `Sentry · ${subdomain}`, title: 'Sentry issue' }
						: undefined
			}
		]
	},
	{
		name: 'Datadog',
		hosts: ['*.datadoghq.com', '*.datadoghq.eu'],
		faviconHost: 'datadoghq.com',
		routes: [
			{
				path: 'dashboard/:id/:slug?',
				card: ({ params }) =>
					/^[a-z0-9]{3}-[a-z0-9]{3}-[a-z0-9]{3}$/.test(params.id!)
						? {
								icon: 'dashboard',
								context: 'Datadog',
								title: slugTitle(params.slug) ?? 'Datadog dashboard'
							}
						: undefined
			},
			{
				path: 'monitors/:id',
				card: ({ params }) =>
					isNumber(params.id)
						? { icon: 'alert', context: 'Datadog', title: 'Datadog monitor' }
						: undefined
			},
			{
				path: 'notebook/:id/:slug?',
				card: ({ params }) =>
					isNumber(params.id)
						? {
								icon: 'document',
								context: 'Datadog',
								title: slugTitle(params.slug) ?? 'Datadog notebook'
							}
						: undefined
			}
		]
	},
	{
		name: 'PagerDuty',
		hosts: ['*.pagerduty.com'],
		faviconHost: 'pagerduty.com',
		routes: [
			{ path: 'incidents/:id', card: noun('alert', 'PagerDuty', 'PagerDuty incident', true) },
			{
				path: 'service-directory/:id',
				card: noun('server', 'PagerDuty', 'PagerDuty service', true)
			}
		]
	},
	{
		name: 'Langfuse',
		hosts: ['cloud.langfuse.com', '*.cloud.langfuse.com'],
		faviconHost: 'langfuse.com',
		routes: [
			{ path: 'project/:id/traces/:trace', card: noun('record', 'Langfuse', 'Langfuse trace') }
		]
	},
	{
		name: 'Vercel',
		hosts: ['vercel.com'],
		routes: [
			{
				path: ':team/:project/:sub?',
				card: ({ params }) => {
					if (VERCEL_PAGES.has(params.team!)) return undefined
					const context = `Vercel · ${params.team}`
					// Deployment ids mix case and digits; dashboard sections are lowercase words.
					return params.sub && /^(?=.*[A-Z0-9])[A-Za-z0-9]{8,}$/.test(params.sub)
						? { icon: 'deploy', context, title: `${params.project} deployment` }
						: { icon: 'project', context, title: params.project }
				}
			}
		]
	},
	{
		name: 'Netlify',
		hosts: ['app.netlify.com'],
		routes: [
			{
				path: 'sites/:site/deploys/:id',
				card: ({ params }) => ({
					icon: 'deploy',
					context: `Netlify · ${params.site}`,
					title: 'Netlify deploy'
				})
			},
			{
				path: 'sites/:site',
				card: ({ params }) => ({ icon: 'project', context: 'Netlify', title: params.site })
			}
		]
	},
	{
		name: 'Render',
		hosts: ['dashboard.render.com'],
		routes: [
			{
				path: ':kind/:id',
				card: ({ params, url }) => {
					const kind = own(RENDER_KINDS, params.kind)
					if (!kind || !/^(srv|crn)-/.test(params.id!)) return undefined
					return segmentAfter(url, 'deploys')
						? { icon: 'deploy', context: 'Render', title: 'Render deploy' }
						: { icon: 'server', context: 'Render', title: kind }
				}
			}
		]
	},
	{
		name: 'Fly.io',
		hosts: ['fly.io'],
		routes: [
			{
				path: 'apps/:app',
				card: ({ params }) => ({ icon: 'server', context: 'Fly.io', title: params.app })
			}
		]
	},
	{
		name: 'Cloudflare',
		hosts: ['dash.cloudflare.com'],
		routes: [
			{
				path: ':account/workers/services/view/:name',
				card: ({ params }) => ({
					icon: 'server',
					context: 'Cloudflare',
					title: params.name,
					detail: 'Worker'
				})
			},
			{
				path: ':account/:zone',
				card: ({ params }) =>
					/^[0-9a-f]{32}$/.test(params.account!) && params.zone!.includes('.')
						? { icon: 'globe', context: 'Cloudflare', title: params.zone }
						: undefined
			}
		]
	},
	{
		name: 'Supabase',
		hosts: ['supabase.com'],
		routes: [
			{ path: 'dashboard/project/:ref', card: noun('project', 'Supabase', 'Supabase project') }
		]
	},
	{
		name: 'Firebase',
		hosts: ['console.firebase.google.com'],
		routes: [
			{
				path: 'project/:id',
				card: ({ params }) => ({ icon: 'project', context: 'Firebase', title: params.id })
			}
		]
	},
	{
		name: 'DigitalOcean',
		hosts: ['cloud.digitalocean.com'],
		routes: [
			{
				path: 'droplets/:id',
				card: ({ params }) =>
					isNumber(params.id)
						? { icon: 'server', context: 'DigitalOcean', title: 'DigitalOcean droplet' }
						: undefined
			},
			{ path: 'apps/:id', card: noun('server', 'DigitalOcean', 'DigitalOcean app') }
		]
	}
]
