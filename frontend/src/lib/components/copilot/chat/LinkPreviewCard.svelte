<script lang="ts">
	import {
		BookMarked,
		Box,
		Building2,
		Calendar,
		CirclePlay,
		CircleDot,
		ClipboardList,
		Contact,
		CreditCard,
		File,
		FileCode,
		FileText,
		Folder,
		GitCommitHorizontal,
		GitPullRequest,
		Globe,
		Handshake,
		Hash,
		Image,
		LayoutDashboard,
		Link,
		Mail,
		MessageSquare,
		MessagesSquare,
		Music,
		Package,
		PenTool,
		Presentation,
		Receipt,
		Rocket,
		Rows3,
		Server,
		Sheet,
		ShoppingCart,
		Siren,
		SquareCheckBig,
		SquareKanban,
		Ticket,
		UserRound,
		Video,
		Workflow
	} from 'lucide-svelte'
	import { workspaceStore } from '$lib/stores'
	import { failedFaviconHosts, faviconUrl, loadLinkPreview, type LinkPreview } from './linkPreview'
	import { servicePreview, type ServiceIcon } from './linkServices/index'

	let { href, host }: { href: string; host: string } = $props()

	// Mounted only while the tooltip is open, so the request starts on the first hover.
	const previewPromise: Promise<LinkPreview> = $derived(
		$workspaceStore ? loadLinkPreview($workspaceStore, href) : Promise.resolve({})
	)

	// Grey on purpose: GitHub and Linear colour these by state (open, merged, done), which the
	// URL and Open Graph do not carry, so a coloured icon would claim a state we do not know.
	const ICONS: Record<ServiceIcon, typeof Link> = {
		pull: GitPullRequest,
		issue: CircleDot,
		discussion: MessagesSquare,
		commit: GitCommitHorizontal,
		code: FileCode,
		file: File,
		folder: Folder,
		repo: BookMarked,
		project: Box,
		page: FileText,
		message: MessageSquare,
		channel: Hash,
		design: PenTool,
		document: FileText,
		spreadsheet: Sheet,
		presentation: Presentation,
		form: ClipboardList,
		video: CirclePlay,
		link: Link,
		task: SquareCheckBig,
		board: SquareKanban,
		ticket: Ticket,
		alert: Siren,
		dashboard: LayoutDashboard,
		pipeline: Workflow,
		deploy: Rocket,
		server: Server,
		globe: Globe,
		contact: Contact,
		company: Building2,
		deal: Handshake,
		payment: CreditCard,
		order: ShoppingCart,
		invoice: Receipt,
		calendar: Calendar,
		mail: Mail,
		meeting: Video,
		music: Music,
		image: Image,
		package: Package,
		record: Rows3,
		user: UserRound
	}
</script>

{#snippet header(text: string)}
	<div class="flex items-center gap-1.5 min-w-0 text-2xs text-secondary">
		{#if !failedFaviconHosts.has(host)}
			<img src={faviconUrl(host)} alt="" class="w-3.5 h-3.5 shrink-0 rounded-sm" />
		{/if}
		<span class="truncate">{text}</span>
	</div>
{/snippet}

{#snippet card(preview: LinkPreview)}
	{@const service = servicePreview(href, preview)}
	<div class="flex flex-col gap-1 w-80">
		{#if service}
			{@const Icon = ICONS[service.icon]}
			{@render header(service.context)}
			{#if service.title || service.ref}
				<div class="flex items-start gap-1.5">
					<Icon size={14} class="shrink-0 mt-px text-secondary" />
					<div class="text-xs font-semibold text-emphasis line-clamp-2">
						{service.title ?? ''}
						{#if service.ref}<span class="font-normal text-secondary">{service.ref}</span>{/if}
					</div>
				</div>
			{/if}
			{#if service.detail}
				<div class="text-2xs text-secondary">{service.detail}</div>
			{/if}
			{#if service.description}
				<div class="text-2xs text-secondary line-clamp-3">{service.description}</div>
			{/if}
		{:else}
			{@render header(preview.site_name ?? host)}
			{#if preview.title}
				<div class="text-xs font-semibold text-emphasis line-clamp-2">{preview.title}</div>
			{/if}
			{#if preview.description}
				<div class="text-2xs text-secondary line-clamp-3">{preview.description}</div>
			{/if}
		{/if}
		<div class="text-2xs text-hint truncate">{href}</div>
	</div>
{/snippet}

{#await previewPromise}
	{@render card({})}
{:then preview}
	{@render card(preview)}
{/await}
