import { describe, expect, it } from 'vitest'
import { servicePreview } from './index'

const card = (href: string, title?: string, description?: string) => {
	const p = servicePreview(href, { title, description })
	return p && [p.icon, p.context, p.ref, p.title, p.description]
}

// GitHub titles as github.com served them; the parser breaks if GitHub changes these formats.
describe('GitHub', () => {
	it('splits a pull request title into title, author and number', () => {
		expect(
			servicePreview('https://github.com/windmill-labs/windmill/pull/13285/files', {
				title:
					'feat: show diff counts by Guilhem-lm · Pull Request #13285 · windmill-labs/windmill',
				description: 'Summary'
			})
		).toEqual({
			icon: 'pull',
			context: 'windmill-labs/windmill',
			ref: '#13285',
			title: 'feat: show diff counts',
			detail: 'by Guilhem-lm',
			description: 'Summary'
		})
	})

	it('reads issues, commits, org discussions, files and repos', () => {
		expect(
			card('https://github.com/o/r/issues/7', 'bug: misread · Issue #7 · o/r', 'blurb')
		).toEqual(['issue', 'o/r', '#7', 'bug: misread', 'blurb'])
		expect(
			card('https://github.com/o/r/commit/4f46760652', 'fix: keep types · o/r@4f46760', 'msg')
		).toEqual(['commit', 'o/r', '4f46760', 'fix: keep types', undefined])
		expect(
			card(
				'https://github.com/orgs/community/discussions/1',
				'Welcome to GitHub product feedback · community · Discussion #1'
			)
		).toEqual(['discussion', 'community', '#1', 'Welcome to GitHub product feedback', undefined])
		expect(
			card('https://github.com/o/r/blob/main/src/a.rs', 'r/src/a.rs at main · o/r', 'blurb')
		).toEqual(['code', 'o/r', 'main', 'src/a.rs', undefined])
		expect(card('https://github.com/o/r', 'GitHub - o/r: A tool', 'blurb')).toEqual([
			'repo',
			'o/r',
			undefined,
			undefined,
			'blurb'
		])
	})
})

// These services serve the server a login page or a generic card, so the URL alone decides.
describe('services read from the URL', () => {
	it('ignores the generic page title of Linear and Notion', () => {
		expect(
			card('https://linear.app/acme/issue/WIN-2544/add-options-field', 'Linear', 'Plan')
		).toEqual(['issue', 'Linear · acme', 'WIN-2544', 'Add options field', undefined])
		expect(
			card(
				'https://www.notion.so/acme/Q4-Planning-0123456789abcdef0123456789abcdef',
				'Notion | Where teams and agents work together'
			)
		).toEqual(['page', 'Notion · acme', undefined, 'Q4 Planning', undefined])
		expect(card('https://www.notion.so/0123456789abcdef0123456789abcdef')?.[3]).toBe('Notion page')
	})

	it('reads Jira keys, Slack messages and Figma files', () => {
		expect(card('https://acme.atlassian.net/browse/WM-12')).toEqual([
			'issue',
			'Jira · acme',
			'WM-12',
			'Jira issue',
			undefined
		])
		expect(card('https://acme.slack.com/archives/C0123/p1700000000123456')?.slice(0, 4)).toEqual([
			'message',
			'Slack · acme',
			undefined,
			'Message in a channel'
		])
		expect(card('https://www.figma.com/design/AbC123/Onboarding-flow?node-id=1-2')).toEqual([
			'design',
			'Figma · Design file',
			undefined,
			'Onboarding flow',
			undefined
		])
	})

	it('keeps a shared Google file title but not a sign-in page', () => {
		expect(card('https://docs.google.com/spreadsheets/d/1abc/edit', 'Budget 2027')?.[3]).toBe(
			'Budget 2027'
		)
		expect(card('https://docs.google.com/document/d/1abc/edit', 'Google Docs: Sign-in')?.[3]).toBe(
			'Document'
		)
	})

	it('leaves other hosts to the page preview', () => {
		expect(servicePreview('https://example.com/o/r/-/merge_requests/1', {})).toBeUndefined()
	})
})

// One row per URL format: [url, page title the server fetched, [icon, context, ref, title]].
type Row = [string, string | undefined, (string | undefined)[] | undefined]
const short = (href: string, title?: string) => card(href, title)?.slice(0, 4)

describe.each<[string, Row[]]>([
	[
		'code and CI',
		[
			[
				'https://gitlab.com/gitlab-org/gitlab/-/merge_requests/150000/diffs',
				'Upgrade to Gemnasium v5 (!150000) · Merge requests · GitLab.org / GitLab · GitLab',
				['pull', 'gitlab-org/gitlab', '!150000', 'Upgrade to Gemnasium v5']
			],
			[
				'https://gitlab.com/a/b/c/-/issues/7',
				'Sign in · GitLab',
				['issue', 'a/b/c', '#7', 'Issue']
			],
			[
				'https://gitlab.com/o/r/-/blob/main/src/a.rs',
				undefined,
				['code', 'o/r', 'main', 'src/a.rs']
			],
			[
				'https://bitbucket.org/acme/api/pull-requests/42/diff',
				undefined,
				['pull', 'acme/api', '#42', 'Pull request']
			],
			[
				'https://bitbucket.org/acme/api/issues/3/login-fails',
				undefined,
				['issue', 'acme/api', '#3', 'Login fails']
			],
			[
				'https://app.circleci.com/pipelines/github/acme/api/1234/workflows/0f2e/jobs/5678',
				undefined,
				['pipeline', 'CircleCI · acme/api', '#5678', 'Job']
			],
			[
				'https://hub.docker.com/r/windmilllabs/windmill',
				undefined,
				['package', 'Docker Hub', undefined, 'windmilllabs/windmill']
			],
			[
				'https://hub.windmill.dev/scripts/slack/1284/send-message-to-channel-slack',
				'Send Message to Channel — slack script | Windmill Hub',
				['code', 'Windmill Hub · slack', undefined, 'Send Message to Channel']
			],
			[
				'https://hub.windmill.dev/flows/13/publish-mentions',
				'Windmill Hub',
				['pipeline', 'Windmill Hub', undefined, 'Publish mentions']
			]
		]
	],
	[
		'monitoring and hosting',
		[
			[
				'https://acme.sentry.io/issues/4567/?project=1',
				undefined,
				['alert', 'Sentry · acme', undefined, 'Sentry issue']
			],
			[
				'https://sentry.io/organizations/acme/issues/4567/',
				undefined,
				['alert', 'Sentry · acme', undefined, 'Sentry issue']
			],
			[
				'https://app.datadoghq.com/dashboard/abc-def-ghi/api-latency',
				undefined,
				['dashboard', 'Datadog', undefined, 'Api latency']
			],
			[
				'https://acme.pagerduty.com/incidents/Q1ABCDEF',
				undefined,
				['alert', 'PagerDuty · acme', undefined, 'PagerDuty incident']
			],
			[
				'https://cloud.langfuse.com/project/clx1/traces/abc',
				undefined,
				['record', 'Langfuse', undefined, 'Langfuse trace']
			],
			[
				'https://vercel.com/acme/web/8vTfQvXr7',
				undefined,
				['deploy', 'Vercel · acme', undefined, 'web deployment']
			],
			[
				'https://vercel.com/acme/web/settings',
				undefined,
				['project', 'Vercel · acme', undefined, 'web']
			],
			['https://vercel.com/docs/functions', undefined, undefined],
			[
				'https://app.netlify.com/sites/acme-docs/deploys/65a1',
				undefined,
				['deploy', 'Netlify · acme-docs', undefined, 'Netlify deploy']
			],
			[
				'https://dashboard.render.com/web/srv-cf3f9c0a1b2c3d4e',
				undefined,
				['server', 'Render', undefined, 'Web service']
			],
			[
				'https://fly.io/apps/acme-api/monitoring',
				undefined,
				['server', 'Fly.io', undefined, 'acme-api']
			],
			[
				'https://dash.cloudflare.com/0123456789abcdef0123456789abcdef/acme.com/dns',
				undefined,
				['globe', 'Cloudflare', undefined, 'acme.com']
			],
			[
				'https://supabase.com/dashboard/project/abcdefghijklmnopqrst/editor',
				undefined,
				['project', 'Supabase', undefined, 'Supabase project']
			],
			[
				'https://console.firebase.google.com/project/acme-prod/overview',
				undefined,
				['project', 'Firebase', undefined, 'acme-prod']
			],
			[
				'https://cloud.digitalocean.com/droplets/123456/graphs',
				undefined,
				['server', 'DigitalOcean', undefined, 'DigitalOcean droplet']
			]
		]
	],
	[
		'projects and tasks',
		[
			[
				'https://acme.atlassian.net/wiki/spaces/ENG/pages/123456/Release+Process',
				'Log in with Atlassian account',
				['page', 'Confluence · acme', undefined, 'Release Process']
			],
			[
				'https://acme.atlassian.net/wiki/spaces/ENG/overview',
				undefined,
				['folder', 'Confluence · acme', undefined, 'ENG space']
			],
			[
				'https://app.asana.com/0/1201/1202/f',
				undefined,
				['task', 'Asana', undefined, 'Asana task']
			],
			[
				'https://app.asana.com/1/1100/project/1201/task/1202?focus=true',
				undefined,
				['task', 'Asana', undefined, 'Asana task']
			],
			[
				'https://app.asana.com/0/1201/list',
				undefined,
				['project', 'Asana', undefined, 'Asana project']
			],
			[
				'https://app.clickup.com/t/9012345/DEV-123',
				undefined,
				['task', 'ClickUp', 'DEV-123', 'ClickUp task']
			],
			[
				'https://trello.com/c/AbCdEf12/42-fix-login-redirect',
				'Trello',
				['task', 'Trello', '#42', 'Fix login redirect']
			],
			[
				'https://acme.monday.com/boards/123/pulses/456',
				undefined,
				['task', 'monday.com · acme', undefined, 'monday.com item']
			],
			[
				'https://miro.com/app/board/uXjVN1abcde=/',
				undefined,
				['board', 'Miro', undefined, 'Miro board']
			],
			[
				'https://airtable.com/appAbCdEfGhIjKlMn/tblAbCdEfGhIjKlMn/viwAbCdEfGhIjKlMn/recAbCdEfGhIjKlMn',
				undefined,
				['record', 'Airtable', undefined, 'Airtable record']
			],
			[
				'https://app.smartsheet.com/sheets/Fx5hW2?view=grid',
				undefined,
				['spreadsheet', 'Smartsheet', undefined, 'Smartsheet sheet']
			],
			[
				'https://docs.getgrist.com/sXsBGDTKau1F/Lightweight-CRM',
				undefined,
				['spreadsheet', 'Grist', undefined, 'Lightweight CRM']
			]
		]
	],
	[
		'docs and knowledge',
		[
			[
				'https://acme.gitbook.io/docs/getting-started/install',
				'Install | Acme Docs',
				['page', 'GitBook · acme', undefined, 'Install']
			],
			[
				'https://acme.readme.io/reference/create-user',
				undefined,
				['page', 'ReadMe · acme', undefined, 'Create user']
			],
			[
				'https://app.contentful.com/spaces/abc/environments/staging/entries/xyz',
				undefined,
				['record', 'Contentful · staging', undefined, 'Contentful entry']
			],
			[
				'https://webflow.com/design/acme-site',
				undefined,
				['page', 'Webflow', undefined, 'acme-site']
			]
		]
	],
	[
		'chat, mail and meetings',
		[
			[
				'https://discord.com/channels/1100/1200/1300000000000000000',
				undefined,
				['message', 'Discord', undefined, 'Message']
			],
			['https://discord.gg/windmill', undefined, ['link', 'Discord', undefined, 'Server invite']],
			[
				'https://teams.microsoft.com/l/message/19:abc@thread.tacv2/1712345678901?tenantId=t&groupId=g&parentMessageId=1712345678901&teamName=Eng&channelName=General&createdTime=1712345678901',
				undefined,
				['message', 'Microsoft Teams · Eng', undefined, 'Message in General']
			],
			[
				'https://teams.microsoft.com/l/channel/19%3Aabc%40thread.tacv2/Releases?groupId=g&tenantId=t',
				undefined,
				['channel', 'Microsoft Teams', undefined, 'Releases']
			],
			[
				'https://chat.google.com/room/AAAAbcd/xyz',
				undefined,
				['message', 'Google Chat', undefined, 'Thread in a space']
			],
			[
				'https://mail.google.com/mail/u/0/#inbox/FMfcgzQXJWbFxxxxxxxx',
				undefined,
				['mail', 'Gmail', undefined, 'Email']
			],
			['https://mail.google.com/mail/u/0/#inbox', undefined, undefined],
			[
				'https://outlook.office.com/mail/inbox/id/AAQkAGI2',
				undefined,
				['mail', 'Outlook', undefined, 'Email']
			],
			[
				'https://calendar.google.com/calendar/event?eid=abc',
				undefined,
				['calendar', 'Google Calendar', undefined, 'Calendar event']
			],
			[
				'https://acme.zoom.us/j/12345678901?pwd=x',
				undefined,
				['meeting', 'Zoom', '12345678901', 'Zoom meeting']
			],
			[
				'https://t.me/durov/400',
				'Pavel Durov',
				['message', 'Telegram · @durov', undefined, 'Post']
			],
			['https://t.me/+AbCdEf', undefined, ['link', 'Telegram', undefined, 'Invite link']],
			[
				'https://matrix.to/#/#windmill:matrix.org',
				undefined,
				['channel', 'Matrix · matrix.org', undefined, '#windmill']
			]
		]
	],
	[
		'files and office',
		[
			['https://forms.gle/AbCdEf123', undefined, ['form', 'Google Forms', undefined, 'Form']],
			['https://app.box.com/file/123456', undefined, ['file', 'Box', undefined, 'Box file']],
			[
				'https://acme.sharepoint.com/:w:/r/sites/Marketing/_layouts/15/Doc.aspx?sourcedoc=%7Babc%7D&file=Launch%20plan.docx&action=default',
				undefined,
				['document', 'SharePoint · Marketing', undefined, 'Launch plan']
			],
			[
				'https://acme.sharepoint.com/:x:/s/Finance/EabcdefToken',
				undefined,
				['spreadsheet', 'SharePoint · Finance', undefined, 'Excel workbook']
			],
			[
				'https://acme-my.sharepoint.com/personal/jane_acme_com/Documents/Q3%20deck.pptx',
				undefined,
				['presentation', 'OneDrive · acme', undefined, 'Q3 deck']
			],
			[
				'https://acme.sharepoint.com/sites/Eng/SitePages/Onboarding.aspx',
				undefined,
				['page', 'SharePoint · Eng', undefined, 'Onboarding']
			],
			[
				'https://1drv.ms/x/s!AbCdEf',
				undefined,
				['spreadsheet', 'OneDrive', undefined, 'Excel workbook']
			]
		]
	],
	[
		'CRM and support',
		[
			[
				'https://app.hubspot.com/contacts/123456/record/0-3/789',
				undefined,
				['deal', 'HubSpot', undefined, 'HubSpot deal']
			],
			[
				'https://app.hubspot.com/contacts/123456/contact/789',
				undefined,
				['contact', 'HubSpot', undefined, 'HubSpot contact']
			],
			[
				'https://acme.lightning.force.com/lightning/r/Opportunity/0065g00000AbCdEAAZ/view',
				undefined,
				['deal', 'Salesforce · acme', undefined, 'Salesforce opportunity']
			],
			[
				'https://acme--uat.sandbox.lightning.force.com/lightning/r/Invoice__c/a015g00000AbCdE/view',
				undefined,
				['record', 'Salesforce · acme', undefined, 'Salesforce invoice']
			],
			[
				'https://acme.my.salesforce.com/5005g00000AbCdE',
				undefined,
				['ticket', 'Salesforce · acme', undefined, 'Salesforce case']
			],
			[
				'https://acme.pipedrive.com/deal/42',
				undefined,
				['deal', 'Pipedrive · acme', undefined, 'Pipedrive deal']
			],
			[
				'https://acme.zendesk.com/agent/tickets/1234',
				undefined,
				['ticket', 'Zendesk · acme', '#1234', 'Zendesk ticket']
			],
			[
				'https://support.zendesk.com/hc/en-us/articles/4408883152794-Adding-custom-fields',
				'Adding custom ticket fields to your tickets and forms',
				[
					'page',
					'Help center · support',
					undefined,
					'Adding custom ticket fields to your tickets and forms'
				]
			],
			[
				'https://acme.freshdesk.com/a/tickets/88',
				undefined,
				['ticket', 'Freshdesk · acme', '#88', 'Freshdesk ticket']
			],
			[
				'https://app.intercom.com/a/inbox/abc123/inbox/shared/all/conversation/215467',
				undefined,
				['message', 'Intercom', undefined, 'Intercom conversation']
			],
			[
				'https://acme.service-now.com/nav_to.do?uri=incident.do%3Fsys_id%3D0123456789abcdef0123456789abcdef%26sysparm_query%3Dnumber%3DINC0010001',
				undefined,
				['alert', 'ServiceNow · acme', 'INC0010001', 'Incident']
			],
			[
				'https://acme.service-now.com/now/sow/record/change_request/0123456789abcdef0123456789abcdef',
				undefined,
				['ticket', 'ServiceNow · acme', undefined, 'Change request']
			]
		]
	],
	[
		'payments and commerce',
		[
			[
				'https://dashboard.stripe.com/test/payments/pi_3Abc',
				undefined,
				['payment', 'Stripe', undefined, 'Stripe payment']
			],
			[
				'https://dashboard.stripe.com/acct_1Abc/customers/cus_Abc',
				undefined,
				['contact', 'Stripe', undefined, 'Stripe customer']
			],
			['https://dashboard.stripe.com/payments', undefined, undefined],
			[
				'https://www.paypal.com/activity/payment/9XY12345AB123456C',
				undefined,
				['payment', 'PayPal', '9XY12345AB123456C', 'PayPal payment']
			],
			[
				'https://admin.shopify.com/store/acme/orders/5551234',
				undefined,
				['order', 'Shopify · acme', undefined, 'Shopify order']
			],
			[
				'https://acme.myshopify.com/admin/products/42',
				undefined,
				['package', 'Shopify · acme', undefined, 'Shopify product']
			],
			[
				'https://app.qbo.intuit.com/app/invoice?txnId=123',
				undefined,
				['invoice', 'QuickBooks', undefined, 'QuickBooks invoice']
			]
		]
	],
	[
		'forms, scheduling, signatures and identity',
		[
			[
				'https://acme.typeform.com/to/RJ9Mb8',
				'Discover Typeform, where forms = fun',
				['form', 'Typeform · acme', undefined, 'Typeform form']
			],
			[
				'https://form.jotform.com/220192862357054',
				undefined,
				['form', 'Jotform', undefined, 'Jotform form']
			],
			[
				'https://acme.formstack.com/forms/contact_us',
				undefined,
				['form', 'Formstack · acme', undefined, 'Contact us']
			],
			[
				'https://calendly.com/jane-doe/intro-call',
				'Calendly',
				['calendar', 'Calendly · jane-doe', undefined, 'Intro call']
			],
			['https://calendly.com/app/scheduled_events', undefined, undefined],
			[
				'https://app.docusign.com/documents/details/0f1e2d3c',
				undefined,
				['document', 'DocuSign', undefined, 'DocuSign envelope']
			],
			[
				'https://app.pandadoc.com/a/#/documents/AbCdEf123',
				undefined,
				['document', 'PandaDoc', undefined, 'PandaDoc document']
			],
			[
				'https://acme-admin.okta.com/admin/user/profile/view/00u690dwq7LP0fTIF0x7',
				undefined,
				['user', 'Okta · acme', undefined, 'Okta user']
			],
			[
				'https://acme-admin.okta.com/admin/00g63lwgl1qHdgDfZ0x7',
				undefined,
				['user', 'Okta · acme', undefined, 'Okta group']
			]
		]
	],
	[
		'social and media',
		[
			[
				'https://open.spotify.com/intl-fr/track/4cOdK2wGLETKBW3PvgPWqT',
				'Never Gonna Give You Up',
				['music', 'Spotify', undefined, 'Never Gonna Give You Up']
			],
			[
				'https://www.reddit.com/r/rust/comments/1b3nkzk/announcing_rust_1770/',
				'Reddit',
				['discussion', 'Reddit · r/rust', undefined, 'Announcing rust 1770']
			],
			[
				'https://www.linkedin.com/posts/janedoe_we-are-hiring-activity-7180000000000000000-AbCd',
				undefined,
				['message', 'LinkedIn', undefined, 'We are hiring']
			],
			[
				'https://www.linkedin.com/company/windmill-dev/',
				undefined,
				['company', 'LinkedIn', undefined, 'Windmill dev']
			],
			[
				'https://bsky.app/profile/bsky.app/post/3l6oveex3ii2l',
				'Bluesky (@bsky.app)',
				['message', 'Bluesky · @bsky.app', undefined, 'Post']
			],
			[
				'https://news.ycombinator.com/item?id=38500000',
				'How close are we to storing data in DNA? | Hacker News',
				['discussion', 'Hacker News', undefined, 'How close are we to storing data in DNA?']
			],
			[
				'https://www.pinterest.com/pin/99360735500167749/',
				undefined,
				['image', 'Pinterest', undefined, 'Pin']
			],
			[
				'https://buttondown.com/hillelwayne/archive/why-boilerplate/',
				'Why do we call it "boilerplate code?"',
				['mail', 'Buttondown · hillelwayne', undefined, 'Why do we call it "boilerplate code?"']
			],
			[
				'https://mailchi.mp/acme/spring-newsletter',
				undefined,
				['mail', 'Mailchimp · acme', undefined, 'Spring newsletter']
			]
		]
	]
])('%s', (_, rows) => {
	it.each(rows)('%s', (href, title, expected) => {
		expect(short(href, title)).toEqual(expected)
	})
})

describe('details read from the URL or the page', () => {
	it('dates a Discord message from its id and keeps a Telegram post text', () => {
		expect(
			servicePreview('https://discord.com/channels/1/2/1300000000000000000', {})?.detail
		).toContain('2024')
		expect(
			servicePreview('https://t.me/durov/400', { title: 'Pavel Durov', description: 'Text' })
		).toMatchObject({ detail: 'by Pavel Durov', description: 'Text' })
	})

	it('marks Stripe test mode and ignores prototype keys in lookup tables', () => {
		expect(servicePreview('https://dashboard.stripe.com/test/invoices/in_1', {})?.detail).toBe(
			'Test mode'
		)
		expect(servicePreview('https://dashboard.stripe.com/constructor/x_1', {})).toBeUndefined()
		expect(servicePreview('https://figma.com/constructor/x_1', {})).toBeUndefined()
	})

	it('reads a `www.` host like the bare one', () => {
		expect(servicePreview('https://www.youtu.be/dQw4w9WgXcQ', {})).toBeDefined()
		expect(servicePreview('https://www.paypal.me/windmill', {})).toBeDefined()
	})
})
