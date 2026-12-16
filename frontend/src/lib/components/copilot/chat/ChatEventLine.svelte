<script lang="ts">
	import { CircleStop, History, Timer } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import type { ChatEventKind } from './shared'

	interface Props {
		kind: ChatEventKind | 'job_finished'
		text: string
		isLast?: boolean
	}

	let { kind, text, isLast = false }: Props = $props()

	const icons = { stopped: CircleStop, dropped: History, job_finished: Timer }
	const Icon = $derived(icons[kind])
</script>

<p
	class={twMerge(
		'my-3 px-2 flex items-center justify-center gap-1 text-2xs text-tertiary',
		isLast && 'mb-12'
	)}
	data-chat-event={kind}
>
	<Icon size={12} class="shrink-0" />
	<span class="min-w-0 break-words">{text}</span>
</p>
