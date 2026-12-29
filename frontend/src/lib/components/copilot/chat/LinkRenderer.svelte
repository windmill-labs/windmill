<script lang="ts">
	import type { Snippet } from 'svelte'
	import { ExternalLink, PanelRight } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import ItemIcon from '$lib/components/common/table/ItemIcon.svelte'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import {
		hasToolDisplayActionHandler,
		runToolDisplayAction
	} from './createdResourceActions.svelte'
	import {
		workspaceItemAction,
		workspaceItemRegistry,
		type WindmillItemKind,
		type WorkspaceItemTargetKind
	} from './workspaceItems.svelte'
	import { safeHref } from '$lib/utils/safeHref'
	import { isOfflineReplay } from '$lib/components/recording/offlineReplay.svelte'
	import { failedFaviconHosts, faviconHostname, faviconUrl, linkCardsAllowed } from './linkPreview'
	import LinkPreviewCard from './LinkPreviewCard.svelte'

	type Props = {
		href?: string
		children?: Snippet
		'data-wm-kind'?: WindmillItemKind
		'data-wm-path'?: string
		'data-wm-target-kind'?: WorkspaceItemTargetKind
		'data-wm-raw-app'?: string
		'data-wm-workspace'?: string
		title?: string
	}
	let {
		href,
		children,
		'data-wm-kind': wmKind,
		'data-wm-path': wmPath,
		'data-wm-target-kind': wmTargetKind,
		'data-wm-raw-app': wmRawApp,
		'data-wm-workspace': wmWorkspace,
		title
	}: Props = $props()

	const wmIcon = $derived(
		wmWorkspace && wmPath ? workspaceItemRegistry.resolve(wmWorkspace, wmPath)?.icon : undefined
	)

	// The session tabs ride with the sessions page, so a surface can render this pill with nothing
	// able to open one.
	const available = $derived.by(() => {
		const action = workspaceItemAction(wmKind, wmPath, wmTargetKind, wmRawApp === 'true')
		return action && hasToolDisplayActionHandler(action.type) ? action : undefined
	})
	// Only the preview panel takes the plain click; any other action stays in the hover menu
	// beside the outbound link.
	const previewAction = $derived(available?.type === 'open_item_preview' ? available : undefined)

	const allowedHref = $derived(safeHref(href, window.location.href))
	const linkCardsSettled = linkCardsAllowed()
	// The public replay page promises to issue no third-party request.
	const faviconHost = $derived(
		linkCardsSettled() && !isOfflineReplay() ? faviconHostname(allowedHref) : undefined
	)

	async function openAvailable() {
		if (available) await runToolDisplayAction(available)
	}

	async function onclick(event: MouseEvent) {
		// Modifier clicks still reach the tab from the pill itself, so leave them to the browser.
		if (!previewAction || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
		event.preventDefault()
		await runToolDisplayAction(previewAction)
	}

	const menuItemClass = 'w-full justify-start no-underline'
</script>

{#snippet pill()}
	<a
		href={allowedHref}
		target={previewAction ? undefined : '_blank'}
		rel={previewAction ? undefined : 'noopener noreferrer'}
		title={available ? undefined : title || `Open ${wmPath} in a new tab`}
		{onclick}
		class="inline-flex items-baseline gap-1 px-1 rounded hover:bg-surface-hover text-primary no-underline font-mono align-baseline"
	>
		<span class="inline-flex self-center shrink-0">
			<ItemIcon kind={wmKind!} path={wmPath} icon={wmIcon} workspace={wmWorkspace} size={12} />
		</span>
		{@render children?.()}
	</a>
{/snippet}

{#if allowedHref}
	{#if wmKind && available}
		<!-- A Tooltip rather than Menu/Popover: those wrap their trigger in a <button>, which
		     cannot hold the pill's <a>, and the pill must stay a real link for cmd/middle-click.
		     The menu floats over the text, so opening it never reflows the sentence. -->
		<Tooltip placement="top-start" openDelay={200} closeDelay={150} customBgClass="bg-surface p-1">
			{@render pill()}
			{#snippet text()}
				<div class="flex flex-col min-w-36">
					<Button
						variant="subtle"
						unifiedSize="sm"
						startIcon={{ icon: PanelRight }}
						btnClasses={menuItemClass}
						onClick={openAvailable}
					>
						{previewAction ? 'Open in panel' : 'Open in editor'}
					</Button>
					<Button
						variant="subtle"
						unifiedSize="sm"
						startIcon={{ icon: ExternalLink }}
						btnClasses={menuItemClass}
						href={allowedHref}
						target="_blank"
					>
						Open in new tab
					</Button>
				</div>
			{/snippet}
		</Tooltip>
	{:else if wmKind}
		{@render pill()}
	{:else if faviconHost}
		{@const host = faviconHost}
		<Tooltip placement="top-start" openDelay={400} closeDelay={100} customBgClass="bg-surface">
			<a href={allowedHref} target="_blank" rel="noopener noreferrer" {title}>
				{#if !failedFaviconHosts.has(host)}
					<img
						src={faviconUrl(host)}
						alt=""
						loading="lazy"
						class="inline-block w-3.5 h-3.5 mr-1 rounded-sm align-[-0.2em] not-prose"
						onerror={() => failedFaviconHosts.add(host)}
					/>
				{/if}{@render children?.()}
			</a>
			{#snippet text()}
				<LinkPreviewCard href={allowedHref} {host} />
			{/snippet}
		</Tooltip>
	{:else}
		<a href={allowedHref} target="_blank" rel="noopener noreferrer" {title}>
			{@render children?.()}
		</a>
	{/if}
{:else}
	<!-- An empty or unsafe href still has text; drop only the link. -->
	{@render children?.()}
{/if}
