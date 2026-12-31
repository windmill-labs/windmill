<script lang="ts">
	import MarkdownCodeBlock from '$lib/components/MarkdownCodeBlock.svelte'
	import { getChatViewHost } from '../chatViewHost'

	// Chat `pre` renderer: the shared MarkdownCodeBlock with mermaid diagrams on.
	const chatHost = getChatViewHost()
</script>

<MarkdownCodeBlock renderMermaid={!chatHost.untrustedTranscript} renderDisplay />
