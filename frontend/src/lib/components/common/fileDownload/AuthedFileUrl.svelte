<script lang="ts">
	import { onDestroy, type Snippet } from 'svelte'
	import { Loader2 } from 'lucide-svelte'
	import { fetchViaClient, shouldDownloadViaClient } from '$lib/utils/downloadFile'

	interface Props {
		/** An API URL, starting with `/api/`. */
		url: string
		children: Snippet<[src: string]>
	}

	let { url, children }: Props = $props()

	// An `<img>` or PDF viewer loads its URL with the page's cookie only. A page that
	// authenticates with a token instead (an app in its sandboxed, cookieless iframe) gets
	// the file through the client, which sends the token, and shows it from a blob URL.
	let objectUrl: string | undefined
	function release() {
		if (objectUrl) URL.revokeObjectURL(objectUrl)
		objectUrl = undefined
	}
	onDestroy(release)

	let src = $derived.by(() => {
		if (!shouldDownloadViaClient()) return Promise.resolve(url)
		return fetchViaClient(url.replace(/^\/api/, '')).then(async (response) => {
			if (!response.ok) throw new Error(`${response.status} ${await response.text()}`)
			release()
			objectUrl = URL.createObjectURL(await response.blob())
			return objectUrl
		})
	})
</script>

{#await src}
	<div class="flex items-center gap-1 p-3 text-2xs text-secondary">
		<Loader2 size={12} class="animate-spin" /> Loading preview
	</div>
{:then src}
	{@render children(src)}
{:catch e}
	<div class="p-3 text-xs text-secondary break-words">
		Could not load the preview: {e?.message ?? e}
	</div>
{/await}
