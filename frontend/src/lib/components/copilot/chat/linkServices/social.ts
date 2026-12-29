// Social and media
import { isNumber, noun, own, ownTitle, pageTitle, segments, slugTitle } from './helpers'
import type { Service } from './types'

const SPOTIFY_KINDS: Record<string, string> = {
	track: 'Song',
	album: 'Album',
	playlist: 'Playlist',
	artist: 'Artist',
	episode: 'Podcast episode',
	show: 'Podcast',
	audiobook: 'Audiobook'
}

export const socialServices: Service[] = [
	{
		name: 'YouTube',
		hosts: ['youtube.com', 'm.youtube.com', 'youtu.be'],
		routes: [
			{
				path: ':first?/:second?',
				card: ({ params, url, preview }) => {
					const id =
						url.hostname === 'youtu.be'
							? params.first
							: params.first === 'shorts' || params.first === 'live'
								? params.second
								: url.searchParams.get('v')
					if (!id) return undefined
					return {
						icon: 'video',
						context: 'YouTube',
						title: pageTitle(preview, / - YouTube$/, /^YouTube$/) ?? 'Video',
						description: preview.description
					}
				}
			}
		]
	},
	{
		name: 'Spotify',
		hosts: ['open.spotify.com'],
		routes: [
			{
				// Public pages titled by the item; a song's description reads `Artist · Album · Song · 1987`.
				path: ':first',
				card: ({ url, preview }) => {
					const parts = segments(url)
					const [kind, id] = parts[0].startsWith('intl-') ? parts.slice(1) : parts
					const label = own(SPOTIFY_KINDS, kind)
					if (!label || !id) return undefined
					const title = ownTitle(preview, /^Spotify/)
					return {
						icon: 'music',
						context: 'Spotify',
						title: title ?? label,
						description: title ? preview.description : undefined
					}
				}
			}
		]
	},
	{
		name: 'Reddit',
		hosts: ['reddit.com', '*.reddit.com'],
		faviconHost: 'reddit.com',
		routes: [
			{
				path: 'r/:sub/comments/:id/:slug?',
				card: ({ params }) => ({
					icon: 'discussion',
					context: `Reddit · r/${params.sub}`,
					title: slugTitle(params.slug) ?? 'Reddit post'
				})
			},
			{
				path: 'r/:sub/s/:id',
				card: ({ params }) => ({
					icon: 'discussion',
					context: `Reddit · r/${params.sub}`,
					title: 'Reddit post'
				})
			},
			{
				path: 'r/:sub',
				card: ({ params, url }) =>
					segments(url).length === 2
						? { icon: 'channel', context: 'Reddit', title: `r/${params.sub}` }
						: undefined
			},
			{
				path: ':kind/:name',
				card: ({ params }) =>
					params.kind === 'user' || params.kind === 'u'
						? { icon: 'user', context: 'Reddit', title: `u/${params.name}` }
						: undefined
			}
		]
	},
	{
		name: 'LinkedIn',
		hosts: ['linkedin.com', '*.linkedin.com'],
		faviconHost: 'linkedin.com',
		routes: [
			{
				// `<author>_<first-words>-activity-<id>-<hash>`
				path: 'posts/:slug',
				card: ({ params }) => {
					const m = params.slug!.match(/^([^_]+)_(.*?)-(?:activity|ugcPost|share)-\d+/)
					return {
						icon: 'message',
						context: 'LinkedIn',
						title: (m && slugTitle(m[2])) || 'LinkedIn post',
						detail: m ? `by ${m[1]}` : undefined
					}
				}
			},
			{ path: 'feed/update/:urn', card: noun('message', 'LinkedIn', 'LinkedIn post') },
			{ path: 'pulse/:slug', card: noun('page', 'LinkedIn', 'LinkedIn article') },
			{
				// Profile names may end with a generated suffix: `jane-doe-4b1a2c3d`.
				path: 'in/:user',
				card: ({ params }) => ({
					icon: 'user',
					context: 'LinkedIn',
					title: slugTitle(params.user!.replace(/-[0-9a-f]{6,}$/, '')) ?? params.user
				})
			},
			{
				path: 'company/:name',
				card: ({ params }) => ({
					icon: 'company',
					context: 'LinkedIn',
					title: slugTitle(params.name) ?? params.name
				})
			},
			{
				// `/jobs/view/<id>` or `/jobs/view/<title>-at-<company>-<id>`
				path: 'jobs/view/:slug',
				card: ({ params }) => ({
					icon: 'company',
					context: 'LinkedIn',
					title: slugTitle(params.slug!.replace(/-?\d+$/, '')) ?? 'LinkedIn job'
				})
			}
		]
	},
	{
		name: 'Bluesky',
		hosts: ['bsky.app'],
		routes: [
			{
				// Profiles and posts are public: `Name (@handle)` is the author, the description the
				// post's text or the profile's bio.
				path: 'profile/:handle/:kind?/:id?',
				card: ({ params, preview }) => {
					const author = preview.title?.match(/^(.*) \(@[^)]+\)$/)?.[1]
					const description = author ? preview.description : undefined
					const context = `Bluesky · @${params.handle}`
					if (params.kind === 'post' && params.id)
						return {
							icon: 'message',
							context,
							title: 'Post',
							detail: author && `by ${author}`,
							description
						}
					if (params.kind === 'feed' && params.id)
						return { icon: 'channel', context, title: 'Feed' }
					if (params.kind) return undefined
					return {
						icon: 'user',
						context: 'Bluesky',
						title: author ?? `@${params.handle}`,
						description
					}
				}
			}
		]
	},
	{
		name: 'Hacker News',
		hosts: ['news.ycombinator.com'],
		routes: [
			{
				path: 'item',
				card: ({ url, preview }) =>
					isNumber(url.searchParams.get('id') ?? undefined)
						? {
								icon: 'discussion',
								context: 'Hacker News',
								title: pageTitle(preview, / \| Hacker News$/, /^Hacker News$/) ?? 'Hacker News post'
							}
						: undefined
			},
			{
				path: 'user',
				card: ({ url }) => {
					const id = url.searchParams.get('id')
					return id ? { icon: 'user', context: 'Hacker News', title: id } : undefined
				}
			}
		]
	},
	{
		name: 'Pinterest',
		hosts: ['pinterest.com', '*.pinterest.com'],
		faviconHost: 'pinterest.com',
		routes: [{ path: 'pin/:id', card: noun('image', 'Pinterest', 'Pin') }]
	},
	{
		name: 'Buttondown',
		hosts: ['buttondown.com', 'buttondown.email'],
		routes: [
			{
				// Newsletter archives are public and titled by the issue.
				path: ':user/archive/:slug',
				card: ({ params, preview }) => {
					const title = ownTitle(preview)
					return {
						icon: 'mail',
						context: `Buttondown · ${params.user}`,
						title: title ?? slugTitle(params.slug) ?? 'Newsletter issue',
						description: title ? preview.description : undefined
					}
				}
			}
		]
	},
	{
		name: 'Mailchimp',
		hosts: ['mailchi.mp'],
		routes: [
			{
				path: ':org/:slug',
				card: ({ params }) => ({
					icon: 'mail',
					context: `Mailchimp · ${params.org}`,
					title: slugTitle(params.slug) ?? 'Mailchimp campaign'
				})
			}
		]
	}
]
