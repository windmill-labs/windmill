<script lang="ts">
	import { Globe } from 'lucide-svelte'
	import { isRenderableSourceUrl, type WebSearchSource } from './shared'
	import { failedFaviconHosts, faviconUrl } from './linkPreview'
	import { isOfflineReplay } from '$lib/components/recording/offlineReplay.svelte'

	interface Props {
		sources: WebSearchSource[]
		/** Whether a hostname may be sent to the favicon service. False for the sources a
		 * workspace's own tool returned: those can name internal services, and disclosing
		 * them to a third party is the tool author's call to make, not this card's. */
		favicons?: boolean
	}

	let { sources, favicons = true }: Props = $props()

	// The URLs come from the provider's response or from a tool's own result: only render
	// absolute http(s) ones — anything else (javascript:, data:, relative) must not become
	// an href. Also dedupes; providers can surface the same page several times.
	const uniqueSources = $derived(
		Array.from(
			new Map(sources.filter((s) => isRenderableSourceUrl(s.url)).map((s) => [s.url, s])).values()
		)
	)

	function hostnameOf(url: string): string {
		try {
			return new URL(url).hostname.replace(/^www\./, '')
		} catch {
			return url
		}
	}

	// The favicon is a request to a third party, and the public replay page promises
	// to issue none — a recording comes from an arbitrary origin, so its cited
	// hostnames must not leak from a viewer's browser either. Degrades to the same
	// Globe the blocked/failed case already uses.
	const noFavicons = $derived(!favicons || isOfflineReplay())
</script>

<div class="space-y-2">
	<span class="text-2xs text-hint">Sources:</span>
	<div class="flex flex-col max-h-40 overflow-y-auto">
		{#each uniqueSources as source (source.url)}
			{@const hostname = hostnameOf(source.url)}
			<!-- A blank title is a title the row cannot show, so it names the host instead of
			     rendering a link with no text. -->
			{@const title = source.title?.trim() || undefined}
			<a
				href={source.url}
				target="_blank"
				rel="noopener noreferrer"
				title={source.url}
				class="flex items-center gap-2 py-1 px-1.5 rounded hover:bg-surface-hover min-w-0"
			>
				{#if noFavicons || failedFaviconHosts.has(hostname)}
					<Globe class="w-3.5 h-3.5 shrink-0 text-tertiary" />
				{:else}
					<img
						src={faviconUrl(hostname)}
						alt=""
						loading="lazy"
						class="w-3.5 h-3.5 shrink-0 rounded-sm"
						onerror={() => failedFaviconHosts.add(hostname)}
					/>
				{/if}
				<span class="text-2xs text-primary truncate">{title ?? hostname}</span>
				{#if title}
					<span class="text-2xs text-tertiary truncate shrink-0 max-w-32">{hostname}</span>
				{/if}
			</a>
		{/each}
	</div>
</div>
