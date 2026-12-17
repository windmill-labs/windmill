<script lang="ts">
	import { splitLinks } from './linkify'

	let { text }: { text: string | undefined | null } = $props()

	let parts = $derived(splitLinks(text))
</script>

{#each parts as part, i (i)}{#if part.kind === 'link'}<a
			href={part.href}
			target="_blank"
			rel="noopener noreferrer">{part.href}</a
		>{:else}{part.value}{/if}{/each}
