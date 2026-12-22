// CRM and support
import { articleTitle, isNumber, own, ownTitle, segmentAfter } from './helpers'
import type { RouteContext, Service, ServiceIcon, ServicePreview } from './types'

const HUBSPOT_OBJECTS: Record<string, [ServiceIcon, string]> = {
	'0-1': ['contact', 'HubSpot contact'],
	'0-2': ['company', 'HubSpot company'],
	'0-3': ['deal', 'HubSpot deal'],
	'0-5': ['ticket', 'HubSpot ticket'],
	contact: ['contact', 'HubSpot contact'],
	company: ['company', 'HubSpot company'],
	deal: ['deal', 'HubSpot deal'],
	ticket: ['ticket', 'HubSpot ticket']
}

function hubspotCard({ params }: RouteContext): ServicePreview | undefined {
	const object = own(HUBSPOT_OBJECTS, params.type)
	return object && isNumber(params.id)
		? { icon: object[0], context: 'HubSpot', title: object[1] }
		: undefined
}

const SALESFORCE_OBJECTS: Record<string, [ServiceIcon, string]> = {
	Account: ['company', 'account'],
	Contact: ['contact', 'contact'],
	Lead: ['contact', 'lead'],
	Opportunity: ['deal', 'opportunity'],
	Case: ['ticket', 'case'],
	Task: ['task', 'task'],
	Event: ['calendar', 'event'],
	Campaign: ['project', 'campaign'],
	Contract: ['document', 'contract'],
	Quote: ['invoice', 'quote'],
	Order: ['order', 'order'],
	Report: ['dashboard', 'report'],
	Dashboard: ['dashboard', 'dashboard']
}

// The first three characters of a record id name its object.
const SALESFORCE_ID_PREFIXES: Record<string, string> = {
	'001': 'Account',
	'003': 'Contact',
	'00Q': 'Lead',
	'006': 'Opportunity',
	'500': 'Case',
	'00T': 'Task',
	'00U': 'Event',
	'701': 'Campaign',
	'800': 'Contract',
	'00O': 'Report',
	'01Z': 'Dashboard'
}

const SALESFORCE_RECORD_ID = /^[a-zA-Z0-9]{15}(?:[a-zA-Z0-9]{3})?$/

function salesforceCard(object: string | undefined, subdomain: string): ServicePreview {
	// A sandbox host is `<org>--<sandbox>.sandbox.lightning.force.com`.
	const context = `Salesforce · ${subdomain.split('--')[0]}`
	const known = own(SALESFORCE_OBJECTS, object)
	if (known) return { icon: known[0], context, title: `Salesforce ${known[1]}` }
	const custom = object?.replace(/__c$/, '').replace(/_/g, ' ').toLowerCase()
	return { icon: 'record', context, title: custom ? `Salesforce ${custom}` : 'Salesforce record' }
}

const PIPEDRIVE_KINDS: Record<string, [ServiceIcon, string]> = {
	deal: ['deal', 'Pipedrive deal'],
	person: ['contact', 'Pipedrive person'],
	organization: ['company', 'Pipedrive organization']
}

const SERVICENOW_TABLES: Record<string, [ServiceIcon, string]> = {
	incident: ['alert', 'Incident'],
	problem: ['alert', 'Problem'],
	change_request: ['ticket', 'Change request'],
	sc_request: ['ticket', 'Request'],
	sc_req_item: ['ticket', 'Requested item'],
	sc_task: ['task', 'Catalog task'],
	task: ['task', 'Task'],
	kb_knowledge: ['page', 'Knowledge article']
}

// A record opens as `<table>.do?sys_id=…`, wrapped in `nav_to.do?uri=` or the Next Experience
// `/now/nav/ui/classic/params/target/` path (both URL-encoded), or as a workspace's
// `/record/<table>/<sys_id>`.
function serviceNowCard({ url, subdomain }: RouteContext): ServicePreview | undefined {
	let href = url.pathname + url.search
	for (let i = 0; i < 3 && /%[0-9a-f]{2}/i.test(href); i++) {
		try {
			href = decodeURIComponent(href)
		} catch {
			break
		}
	}
	const table =
		href.match(/(\w+)\.do\?(?:.*&)?sys_id=/)?.[1] ??
		href.match(/[?&]table=(\w+)&(?:.*&)?sys_id=/)?.[1] ??
		href.match(/\/record\/(\w+)\/[0-9a-f]{32}/)?.[1]
	if (!table) return undefined
	const [icon, label] = own(SERVICENOW_TABLES, table) ?? ['record', 'Record']
	return {
		icon,
		context: `ServiceNow · ${subdomain}`,
		ref: href.match(/number=([A-Z]+\d+)/)?.[1],
		title: label
	}
}

export const crmServices: Service[] = [
	{
		name: 'HubSpot',
		hosts: ['app.hubspot.com', 'app-eu1.hubspot.com'],
		faviconHost: 'hubspot.com',
		routes: [
			{ path: 'contacts/:portal/record/:type/:id', card: hubspotCard },
			{ path: 'contacts/:portal/:type/:id', card: hubspotCard }
		]
	},
	{
		name: 'Salesforce',
		hosts: ['*.lightning.force.com', '*.my.salesforce.com'],
		faviconHost: 'salesforce.com',
		routes: [
			{
				path: 'lightning/r/:object/:id',
				card: ({ params, subdomain }) =>
					SALESFORCE_RECORD_ID.test(params.id!)
						? salesforceCard(params.object, subdomain)
						: undefined
			},
			{
				// Classic UI: the record id alone.
				path: ':id',
				card: ({ params, subdomain }) =>
					SALESFORCE_RECORD_ID.test(params.id!) && /\d/.test(params.id!)
						? salesforceCard(own(SALESFORCE_ID_PREFIXES, params.id!.slice(0, 3)), subdomain)
						: undefined
			}
		]
	},
	{
		name: 'Pipedrive',
		hosts: ['*.pipedrive.com'],
		faviconHost: 'pipedrive.com',
		routes: [
			{
				path: ':kind/:id',
				card: ({ params, subdomain }) => {
					const kind = own(PIPEDRIVE_KINDS, params.kind)
					return kind && isNumber(params.id)
						? { icon: kind[0], context: `Pipedrive · ${subdomain}`, title: kind[1] }
						: undefined
				}
			}
		]
	},
	{
		name: 'Zendesk',
		hosts: ['*.zendesk.com'],
		faviconHost: 'zendesk.com',
		routes: [
			{
				path: 'agent/tickets/:id',
				card: ({ params, subdomain }) =>
					isNumber(params.id)
						? {
								icon: 'ticket',
								context: `Zendesk · ${subdomain}`,
								ref: `#${params.id}`,
								title: 'Zendesk ticket'
							}
						: undefined
			},
			{
				// Help center articles are public and titled by the article alone.
				path: 'hc/:locale/articles/:slug',
				card: ({ params, subdomain, preview }) => {
					const title = ownTitle(preview, /^(Sign in|Zendesk)/)
					return {
						icon: 'page',
						context: `Help center · ${subdomain}`,
						title: title ?? articleTitle(params.slug) ?? 'Help center article',
						description: title ? preview.description : undefined
					}
				}
			}
		]
	},
	{
		name: 'Freshdesk',
		hosts: ['*.freshdesk.com'],
		faviconHost: 'freshdesk.com',
		routes: [
			{
				path: ':area/tickets/:id',
				card: ({ params, subdomain }) =>
					(params.area === 'a' || params.area === 'helpdesk') && isNumber(params.id)
						? {
								icon: 'ticket',
								context: `Freshdesk · ${subdomain}`,
								ref: `#${params.id}`,
								title: 'Freshdesk ticket'
							}
						: undefined
			},
			{
				path: 'support/solutions/articles/:slug',
				card: ({ params, subdomain }) => ({
					icon: 'page',
					context: `Help center · ${subdomain}`,
					title: articleTitle(params.slug) ?? 'Help center article'
				})
			}
		]
	},
	{
		name: 'Intercom',
		hosts: ['app.intercom.com', 'app.eu.intercom.com', 'app.au.intercom.com'],
		faviconHost: 'intercom.com',
		routes: [
			{
				path: 'a/inbox/:app',
				card: ({ url }) =>
					isNumber(segmentAfter(url, 'conversation'))
						? { icon: 'message', context: 'Intercom', title: 'Intercom conversation' }
						: undefined
			}
		]
	},
	{
		name: 'ServiceNow',
		hosts: ['*.service-now.com'],
		faviconHost: 'servicenow.com',
		routes: [{ path: ':first', card: serviceNowCard }]
	}
]
