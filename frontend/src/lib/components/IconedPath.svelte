<script lang="ts">
	import { truncateHash } from '$lib/utils'
	import { Lock } from 'lucide-svelte'
	import { Badge } from './common'
	import RunnableIcon from './RunnableIcon.svelte'

	interface Props {
		path: string
		kind?: 'script' | 'flow' | 'agent'
		hash?: string | undefined
		class?: string | undefined
	}

	let { path, kind = 'script', hash = undefined, class: clazz = undefined }: Props = $props()
</script>

<div class="flex space-x-2 items-center w-full shrink min-w-0 {clazz ?? ''}">
	<div class="center-center shrink-0">
		<RunnableIcon {kind} {path} width={20} height={20} />
	</div>
	<span class="truncate text-xs text-primary">{path}</span>
	{#if hash && !path.startsWith('hub/')}
		<Badge
			color="blue"
			small
			icon={{ icon: Lock, position: 'left' }}
			wrapperClass="shrink-0"
			title="Always uses version {hash}, even after the script is redeployed"
		>
			Locked to {truncateHash(hash)}
		</Badge>
	{/if}
</div>
