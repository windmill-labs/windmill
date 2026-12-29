// Code, CI and packages
import { isNumber, pageTitle, segmentAfter, segments, slugTitle } from './helpers'
import type { Route, RouteContext, Service, ServiceIcon, ServicePreview } from './types'

// GitHub's titles carry what the URL lacks, in fixed formats such as
// `<title> by <author> · Pull Request #12 · owner/repo`. A title in no known format is kept whole.
function githubCard(icon: ServiceIcon): Route['card'] {
	return ({ params, preview }) => {
		const context = params.owner ? `${params.owner}/${params.repo}` : params.repo!
		let title = preview.title
		let detail: string | undefined
		let ref = params.n && /^\d+$/.test(params.n) ? `#${params.n}` : undefined
		let m: RegExpMatchArray | null | undefined
		if (icon === 'pull' && (m = title?.match(/^(.*) by (\S+) · Pull Request #\d+ · \S+$/))) {
			title = m[1]
			detail = `by ${m[2]}`
		} else if (icon === 'issue' && (m = title?.match(/^(.*) · Issue #\d+ · \S+$/))) {
			title = m[1]
		} else if (icon === 'discussion' && (m = title?.match(/^(.*) · \S+ · Discussion #\d+$/))) {
			title = m[1]
		} else if (icon === 'commit' && (m = title?.match(/^(.*) · \S+@([0-9a-f]+)$/))) {
			;[, title, ref] = m
		} else if (
			(icon === 'code' || icon === 'folder') &&
			(m = title?.match(/^(.*) at (\S+) · \S+$/))
		) {
			// `repo/path/to/file at main`: the repository is already the card's context.
			title = m[1].replace(/^[^/]+\/?/, '') || '/'
			ref = m[2]
		} else if (icon === 'repo' && title?.startsWith('GitHub - ')) {
			title = undefined
		}
		return {
			icon,
			context,
			ref,
			title,
			detail,
			// A file's description is its repository's, a commit's its own message cut mid-way.
			description: ['code', 'folder', 'commit'].includes(icon) ? undefined : preview.description
		}
	}
}

// The project path can nest groups, so it is everything before the `/-/` separator.
function gitlabCard({ url, preview }: RouteContext): ServicePreview | undefined {
	const parts = segments(url)
	const sep = parts.indexOf('-')
	if (sep < 2) return undefined
	const context = parts.slice(0, sep).join('/')
	const [kind, id, ...rest] = parts.slice(sep + 1)
	// `Title (!12) · Merge requests · Group / Project · GitLab`; a private project serves sign-in.
	const title = preview.title?.match(/^(.*) \([!#]\d+\) · /)?.[1]
	const description = title ? preview.description : undefined
	if (kind === 'merge_requests' && isNumber(id))
		return { icon: 'pull', context, ref: `!${id}`, title: title ?? 'Merge request', description }
	if ((kind === 'issues' || kind === 'work_items') && isNumber(id))
		return { icon: 'issue', context, ref: `#${id}`, title: title ?? 'Issue', description }
	if (kind === 'commit' && id)
		return { icon: 'commit', context, ref: id.slice(0, 8), title: 'Commit' }
	if ((kind === 'blob' || kind === 'tree') && id)
		return {
			icon: kind === 'blob' ? 'code' : 'folder',
			context,
			ref: id,
			title: rest.join('/') || '/'
		}
	if (kind === 'pipelines' && isNumber(id))
		return { icon: 'pipeline', context, ref: `#${id}`, title: 'Pipeline' }
	if (kind === 'jobs' && isNumber(id))
		return { icon: 'pipeline', context, ref: `#${id}`, title: 'Job' }
	if (kind === 'wikis' && id)
		return { icon: 'page', context, title: slugTitle(rest.at(-1) ?? id) ?? 'Wiki page' }
	return undefined
}

// Titles read `Send Message to Channel — slack script | Windmill Hub`.
function hubCard(icon: ServiceIcon, kind: string): Route['card'] {
	return ({ params, preview }) => {
		if (!isNumber(params.id)) return undefined
		const title = pageTitle(preview, / — [^—]+ \| Windmill Hub$/, /^Windmill Hub$/)
		return {
			icon,
			context: params.app ? `Windmill Hub · ${params.app}` : 'Windmill Hub',
			title: title ?? slugTitle(params.slug) ?? kind,
			description: title ? preview.description : undefined
		}
	}
}

export const codeServices: Service[] = [
	{
		name: 'GitHub',
		hosts: ['github.com'],
		routes: [
			{ path: 'orgs/:repo/discussions/:n', card: githubCard('discussion') },
			{ path: ':owner/:repo/pull/:n', card: githubCard('pull') },
			{ path: ':owner/:repo/issues/:n', card: githubCard('issue') },
			{ path: ':owner/:repo/discussions/:n', card: githubCard('discussion') },
			{ path: ':owner/:repo/commit/:sha', card: githubCard('commit') },
			{ path: ':owner/:repo/blob', card: githubCard('code') },
			{ path: ':owner/:repo/tree', card: githubCard('folder') },
			{
				path: ':owner/:repo',
				card: (ctx) =>
					ctx.url.pathname.split('/').filter(Boolean).length === 2
						? githubCard('repo')(ctx)
						: undefined
			}
		]
	},
	{
		name: 'GitLab',
		hosts: ['gitlab.com'],
		routes: [{ path: ':group/:project', card: gitlabCard }]
	},
	{
		name: 'Bitbucket',
		hosts: ['bitbucket.org'],
		routes: [
			{
				path: ':workspace/:repo/pull-requests/:n',
				card: ({ params }) =>
					isNumber(params.n)
						? {
								icon: 'pull',
								context: `${params.workspace}/${params.repo}`,
								ref: `#${params.n}`,
								title: 'Pull request'
							}
						: undefined
			},
			{
				path: ':workspace/:repo/issues/:n/:slug?',
				card: ({ params }) =>
					isNumber(params.n)
						? {
								icon: 'issue',
								context: `${params.workspace}/${params.repo}`,
								ref: `#${params.n}`,
								title: slugTitle(params.slug) ?? 'Issue'
							}
						: undefined
			},
			{
				path: ':workspace/:repo/commits/:sha',
				card: ({ params }) => ({
					icon: 'commit',
					context: `${params.workspace}/${params.repo}`,
					ref: params.sha!.slice(0, 8),
					title: 'Commit'
				})
			},
			{
				path: ':workspace/:repo/src/:ref',
				card: ({ params, url }) => ({
					icon: 'code',
					context: `${params.workspace}/${params.repo}`,
					ref: params.ref,
					title: segments(url).slice(4).join('/') || '/'
				})
			}
		]
	},
	{
		name: 'CircleCI',
		hosts: ['app.circleci.com'],
		routes: [
			{
				path: 'pipelines/:vcs/:org/:project/:n',
				card: ({ params, url }) => {
					if (!isNumber(params.n)) return undefined
					const context = `CircleCI · ${params.org}/${params.project}`
					const job = segmentAfter(url, 'jobs')
					return isNumber(job)
						? { icon: 'pipeline', context, ref: `#${job}`, title: 'Job' }
						: { icon: 'pipeline', context, ref: `#${params.n}`, title: 'Pipeline' }
				}
			}
		]
	},
	{
		name: 'Docker Hub',
		hosts: ['hub.docker.com'],
		routes: [
			{
				path: 'r/:namespace/:repo',
				card: ({ params }) => ({
					icon: 'package',
					context: 'Docker Hub',
					title: `${params.namespace}/${params.repo}`
				})
			},
			{
				path: 'repository/docker/:namespace/:repo',
				card: ({ params }) => ({
					icon: 'package',
					context: 'Docker Hub',
					title: `${params.namespace}/${params.repo}`
				})
			},
			{
				path: '_/:name',
				card: ({ params, preview }) => ({
					icon: 'package',
					context: 'Docker Hub',
					title: params.name,
					detail: 'Official image',
					description: preview.description
				})
			}
		]
	},
	{
		name: 'Windmill Hub',
		hosts: ['hub.windmill.dev'],
		routes: [
			{ path: 'scripts/:app/:id/:slug?', card: hubCard('code', 'Script') },
			{ path: 'flows/:id/:slug?', card: hubCard('pipeline', 'Flow') },
			{ path: 'apps/:id/:slug?', card: hubCard('page', 'App') },
			{
				path: 'resource_types/:id/:name',
				card: ({ params }) => ({
					icon: 'package',
					context: 'Windmill Hub · Resource type',
					title: params.name
				})
			},
			{
				path: 'integrations/:app',
				card: ({ params, preview }) => ({
					icon: 'package',
					context: 'Windmill Hub',
					title: pageTitle(preview, / \| Windmill Hub$/, /^Windmill Hub$/) ?? params.app
				})
			}
		]
	}
]
