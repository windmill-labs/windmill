// Design, files and office
import { noun, own, pageTitle, segments, slugTitle } from './helpers'
import type { RouteContext, Service, ServiceIcon, ServicePreview } from './types'

const GOOGLE_DOCS: Record<string, { icon: ServiceIcon; product: string; noun: string }> = {
	document: { icon: 'document', product: 'Google Docs', noun: 'Document' },
	spreadsheets: { icon: 'spreadsheet', product: 'Google Sheets', noun: 'Spreadsheet' },
	presentation: { icon: 'presentation', product: 'Google Slides', noun: 'Presentation' },
	forms: { icon: 'form', product: 'Google Forms', noun: 'Form' }
}

const FIGMA_KINDS: Record<string, string> = {
	file: 'Design file',
	design: 'Design file',
	board: 'FigJam board',
	proto: 'Prototype',
	slides: 'Slide deck'
}

// `/:w:/r/sites/<site>/…` links name the file type by letter (`w` Word, `x` Excel, …).
const OFFICE_KINDS: Record<string, [ServiceIcon, string]> = {
	w: ['document', 'Word document'],
	x: ['spreadsheet', 'Excel workbook'],
	p: ['presentation', 'PowerPoint presentation'],
	o: ['page', 'OneNote notebook'],
	b: ['file', 'PDF'],
	v: ['video', 'Video'],
	i: ['image', 'Image'],
	t: ['file', 'Text file'],
	u: ['file', 'File'],
	f: ['folder', 'Folder']
}

const OFFICE_EXTENSIONS: Record<string, string> = {
	docx: 'w',
	doc: 'w',
	xlsx: 'x',
	xlsm: 'x',
	xls: 'x',
	csv: 'x',
	pptx: 'p',
	ppt: 'p',
	one: 'o',
	pdf: 'b',
	mp4: 'v',
	png: 'i',
	jpg: 'i',
	jpeg: 'i',
	txt: 't'
}

// `<tenant>-my.sharepoint.com` is the tenant's OneDrive. A link is `/:<letter>:/r/<path>` (full
// path), `/:<letter>:/s/<site>/<token>` or `/:<letter>:/g/<path>/<token>`, or the file's own path;
// a `Doc.aspx` link carries the file name in `file=`.
function sharePointCard({ url, subdomain }: RouteContext): ServicePreview | undefined {
	const parts = segments(url)
	const letter = parts[0]?.match(/^:(\w):$/)?.[1]
	const path = letter ? parts.slice(2) : parts
	const site =
		letter && parts[1] === 's'
			? parts[2]
			: path[0] === 'sites' || path[0] === 'teams'
				? path[1]
				: undefined
	const context = subdomain.endsWith('-my')
		? `OneDrive · ${subdomain.slice(0, -3)}`
		: `SharePoint · ${site ?? subdomain}`
	const last = path.at(-1)
	const file =
		url.searchParams.get('file') ??
		(last && /\.\w{2,5}$/.test(last) && !/\.aspx$/i.test(last) ? last : undefined)
	const kind = own(
		OFFICE_KINDS,
		letter ?? own(OFFICE_EXTENSIONS, file?.split('.').pop()?.toLowerCase())
	)
	if (kind) {
		const folder = letter === 'f' && parts[1] === 'r' && path.length > 3 ? last : undefined
		return { icon: kind[0], context, title: file?.replace(/\.\w+$/, '') ?? folder ?? kind[1] }
	}
	const page = last?.match(/^(.+)\.aspx$/i)?.[1]
	if (page && path.includes('SitePages')) return { icon: 'page', context, title: page }
	if (site && path.length === 2)
		return { icon: 'project', context: `SharePoint · ${subdomain}`, title: site }
	return undefined
}

export const fileServices: Service[] = [
	{
		name: 'Figma',
		hosts: ['figma.com'],
		routes: [
			{
				path: ':kind/:key/:name?',
				card: ({ params }) => {
					const label = own(FIGMA_KINDS, params.kind)
					return label
						? {
								icon: 'design',
								context: `Figma · ${label}`,
								title: slugTitle(params.name) ?? label
							}
						: undefined
				}
			}
		]
	},
	{
		name: 'Google Docs',
		hosts: ['docs.google.com'],
		routes: [
			{
				// A shared file serves its real title; a private one nothing or a sign-in page.
				path: ':kind/d/:id',
				card: ({ params, preview }) => {
					const doc = own(GOOGLE_DOCS, params.kind)
					if (!doc) return undefined
					const title = pageTitle(
						preview,
						/ - Google (Docs|Sheets|Slides|Forms)$/,
						/^(Google (Docs|Sheets|Slides|Forms)|Sign in)/
					)
					return { icon: doc.icon, context: doc.product, title: title ?? doc.noun }
				}
			}
		]
	},
	{
		name: 'Google Drive',
		hosts: ['drive.google.com'],
		routes: [
			{
				path: 'file/d/:id',
				card: ({ preview }) => ({
					icon: 'file',
					context: 'Google Drive',
					title: pageTitle(preview, / - Google Drive$/, /^(Google Drive|Sign in)/) ?? 'File'
				})
			},
			{
				path: 'drive',
				card: ({ url, preview }) =>
					url.pathname.includes('/folders/')
						? {
								icon: 'folder',
								context: 'Google Drive',
								title: pageTitle(preview, / - Google Drive$/, /^(Google Drive|Sign in)/) ?? 'Folder'
							}
						: undefined
			}
		]
	},
	{
		name: 'Google Forms',
		hosts: ['forms.gle'],
		routes: [{ path: ':id', card: noun('form', 'Google Forms', 'Form') }]
	},
	{
		name: 'Box',
		hosts: ['app.box.com', '*.app.box.com'],
		faviconHost: 'box.com',
		routes: [
			{ path: 'file/:id', card: noun('file', 'Box', 'Box file') },
			{ path: 'folder/:id', card: noun('folder', 'Box', 'Box folder') },
			{ path: 's/:id', card: noun('file', 'Box', 'Shared file') },
			{ path: 'notes/:id', card: noun('document', 'Box', 'Box Note') }
		]
	},
	{
		name: 'SharePoint',
		hosts: ['*.sharepoint.com'],
		faviconHost: 'sharepoint.com',
		routes: [{ path: ':first', card: sharePointCard }]
	},
	{
		name: 'OneDrive',
		hosts: ['onedrive.live.com', '1drv.ms'],
		faviconHost: 'onedrive.live.com',
		routes: [
			{
				// Short links name the file type by letter: `1drv.ms/x/s!…` is a workbook.
				path: ':first?',
				card: ({ params, url }) => {
					const kind = own(OFFICE_KINDS, params.first?.replace(/:/g, ''))
					if (kind) return { icon: kind[0], context: 'OneDrive', title: kind[1] }
					return url.searchParams.has('id') || url.searchParams.has('resid')
						? { icon: 'file', context: 'OneDrive', title: 'OneDrive file' }
						: undefined
				}
			}
		]
	}
]
