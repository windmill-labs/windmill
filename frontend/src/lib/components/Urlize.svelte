<script lang="ts">
	import { linkifySegments } from '$lib/linkify'

	interface Props {
		text: string
	}

	let { text }: Props = $props()
	let segments = $derived(text ? linkifySegments(text) : [])
</script>

{#each segments as s}{#if s.href}<a
			href={s.href}
			target="_blank"
			rel="noopener noreferrer"
			class="underline break-all">{s.text}</a
		>{:else}{s.text}{/if}{/each}
