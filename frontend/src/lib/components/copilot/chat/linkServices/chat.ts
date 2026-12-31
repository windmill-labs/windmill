// Chat, mail and meetings
import { formatTimestamp, isNumber, noun, ownTitle, segments } from './helpers'
import type { Service } from './types'

// Snowflake ids carry their creation time: milliseconds since 2015 in the bits above 22.
function discordSeconds(id: string): number {
	return (Number(id) / 4194304 + 1420070400000) / 1000
}

const TELEGRAM_PAGES = new Set(
	'addstickers addemoji addtheme setlanguage share proxy socks iv login confirmphone bg invoice'.split(
		' '
	)
)

export const chatServices: Service[] = [
	{
		name: 'Slack',
		hosts: ['*.slack.com'],
		faviconHost: 'slack.com',
		routes: [
			{
				path: 'archives/:channel/:message?',
				card: ({ params, url, subdomain }) => {
					const context = `Slack · ${subdomain}`
					const ts = params.message?.match(/^p(\d{10})\d*$/)?.[1]
					if (!ts) return { icon: 'channel', context, title: 'Channel' }
					return {
						icon: 'message',
						context,
						title: url.searchParams.has('thread_ts') ? 'Reply in a thread' : 'Message in a channel',
						detail: formatTimestamp(Number(ts))
					}
				}
			}
		]
	},
	{
		name: 'Discord',
		hosts: ['discord.com', 'discordapp.com', 'discord.gg'],
		faviconHost: 'discord.com',
		routes: [
			{
				path: 'channels/:guild/:channel/:message?',
				card: ({ params }) => {
					const context = params.guild === '@me' ? 'Discord · Direct messages' : 'Discord'
					if (isNumber(params.message))
						return {
							icon: 'message',
							context,
							title: 'Message',
							detail: formatTimestamp(discordSeconds(params.message))
						}
					return {
						icon: 'channel',
						context,
						title: params.guild === '@me' ? 'Conversation' : 'Channel'
					}
				}
			},
			{ path: 'invite/:code', card: noun('link', 'Discord', 'Server invite') },
			{
				path: ':code',
				card: ({ url }) =>
					url.hostname === 'discord.gg'
						? { icon: 'link', context: 'Discord', title: 'Server invite' }
						: undefined
			}
		]
	},
	{
		name: 'Microsoft Teams',
		hosts: ['teams.microsoft.com', 'teams.cloud.microsoft', 'teams.live.com'],
		faviconHost: 'teams.microsoft.com',
		routes: [
			{
				// Message ids are their creation time in milliseconds.
				path: 'l/message/:thread/:id',
				card: ({ params, url }) => {
					const q = url.searchParams
					const team = q.get('teamName')
					const channel = q.get('channelName')
					const parent = q.get('parentMessageId')
					const created = q.get('createdTime') ?? params.id
					return {
						icon: 'message',
						context: team ? `Microsoft Teams · ${team}` : 'Microsoft Teams',
						title: !channel
							? 'Message in a chat'
							: parent && parent !== params.id
								? `Reply in ${channel}`
								: `Message in ${channel}`,
						detail: isNumber(created) ? formatTimestamp(Number(created) / 1000) : undefined
					}
				}
			},
			{
				path: 'l/channel/:id/:name',
				card: ({ params, url }) => {
					const team = url.searchParams.get('teamName')
					return {
						icon: 'channel',
						context: team ? `Microsoft Teams · ${team}` : 'Microsoft Teams',
						title: params.name
					}
				}
			},
			{ path: 'l/meetup-join', card: noun('meeting', 'Microsoft Teams', 'Teams meeting') },
			{ path: 'meet/:id', card: noun('meeting', 'Microsoft Teams', 'Teams meeting') },
			{ path: 'l/chat/:id', card: noun('message', 'Microsoft Teams', 'Teams chat') }
		]
	},
	{
		name: 'Google Chat',
		hosts: ['chat.google.com'],
		routes: [
			{
				path: 'room/:space/:thread?',
				card: ({ params }) =>
					params.thread
						? { icon: 'message', context: 'Google Chat', title: 'Thread in a space' }
						: { icon: 'channel', context: 'Google Chat', title: 'Space' }
			},
			{ path: 'dm/:id', card: noun('message', 'Google Chat', 'Direct message') }
		]
	},
	{
		name: 'Gmail',
		hosts: ['mail.google.com'],
		routes: [
			{
				// The message is the last part of the hash: `#inbox/FMfcgz…`, `#label/Work/FMfcgz…`.
				path: 'mail',
				card: ({ url }) => {
					const parts = url.hash.slice(1).split('/')
					return parts.length >= 2 && /^[A-Za-z0-9]{16,}$/.test(parts.at(-1)!)
						? { icon: 'mail', context: 'Gmail', title: 'Email' }
						: undefined
				}
			},
			{
				path: 'chat',
				card: ({ url }) => {
					const [, kind] = url.hash.slice(1).split('/')
					if (kind === 'space') return { icon: 'channel', context: 'Google Chat', title: 'Space' }
					if (kind === 'dm')
						return { icon: 'message', context: 'Google Chat', title: 'Direct message' }
					return undefined
				}
			}
		]
	},
	{
		name: 'Outlook',
		hosts: [
			'outlook.office.com',
			'outlook.office365.com',
			'outlook.live.com',
			'outlook.cloud.microsoft'
		],
		routes: [
			{
				path: 'mail',
				card: ({ url }) => {
					const parts = segments(url)
					return parts.includes('id') || (parts.includes('deeplink') && parts.includes('read'))
						? { icon: 'mail', context: 'Outlook', title: 'Email' }
						: undefined
				}
			},
			{
				path: 'owa',
				card: ({ url }) =>
					url.searchParams.has('ItemID')
						? { icon: 'mail', context: 'Outlook', title: 'Email' }
						: undefined
			},
			{
				path: 'calendar',
				card: ({ url }) => {
					const parts = segments(url)
					return parts.includes('item') || (parts.includes('deeplink') && parts.includes('read'))
						? { icon: 'calendar', context: 'Outlook', title: 'Calendar event' }
						: undefined
				}
			}
		]
	},
	{
		name: 'Google Calendar',
		hosts: ['calendar.google.com'],
		routes: [
			{
				path: 'calendar',
				card: ({ url }) =>
					url.searchParams.has('eid') || segments(url).includes('eventedit')
						? { icon: 'calendar', context: 'Google Calendar', title: 'Calendar event' }
						: undefined
			}
		]
	},
	{
		name: 'Zoom',
		hosts: ['zoom.us', '*.zoom.us'],
		faviconHost: 'zoom.us',
		routes: [
			{
				path: 'j/:id',
				card: ({ params }) =>
					isNumber(params.id)
						? { icon: 'meeting', context: 'Zoom', ref: params.id, title: 'Zoom meeting' }
						: undefined
			},
			{
				path: 'w/:id',
				card: ({ params }) =>
					isNumber(params.id)
						? { icon: 'meeting', context: 'Zoom', ref: params.id, title: 'Zoom webinar' }
						: undefined
			},
			{ path: 'rec/share/:id', card: noun('video', 'Zoom', 'Zoom recording') },
			{ path: 'rec/play/:id', card: noun('video', 'Zoom', 'Zoom recording') }
		]
	},
	{
		name: 'Telegram',
		hosts: ['t.me', 'telegram.me'],
		routes: [
			{
				// Public channels and their posts are public: the title is the channel's name and the
				// description the post's text.
				path: ':first',
				card: ({ url, preview }) => {
					let parts = segments(url)
					if (parts[0] === 's') parts = parts.slice(1)
					const [name, post] = parts
					if (!name) return undefined
					if (name.startsWith('+') || name === 'joinchat')
						return { icon: 'link', context: 'Telegram', title: 'Invite link' }
					if (name === 'c')
						return isNumber(parts[2])
							? { icon: 'message', context: 'Telegram', title: 'Message in a private channel' }
							: undefined
					if (!/^\w{4,}$/.test(name) || TELEGRAM_PAGES.has(name)) return undefined
					const author = ownTitle(preview, /^Telegram/)
					const description = author ? preview.description : undefined
					const context = `Telegram · @${name}`
					return isNumber(post)
						? {
								icon: 'message',
								context,
								title: 'Post',
								detail: author && `by ${author}`,
								description
							}
						: { icon: 'channel', context, title: author ?? `@${name}`, description }
				}
			}
		]
	},
	{
		name: 'Matrix',
		hosts: ['matrix.to'],
		routes: [
			{
				// `#/#room:server`, `#/@user:server` or `#/!roomid:server/$event`.
				path: ':first?',
				card: ({ url }) => {
					let target = url.hash.replace(/^#\/?/, '').split('?')[0]
					try {
						target = decodeURIComponent(target)
					} catch {}
					const [id, event] = target.split('/')
					const server = id?.split(':')[1]
					if (!id || !server) return undefined
					const context = `Matrix · ${server}`
					if (id.startsWith('@')) return { icon: 'user', context, title: id }
					if (event) return { icon: 'message', context, title: 'Message' }
					if (id.startsWith('#')) return { icon: 'channel', context, title: id.split(':')[0] }
					if (id.startsWith('!')) return { icon: 'channel', context, title: 'Matrix room' }
					return undefined
				}
			}
		]
	}
]
