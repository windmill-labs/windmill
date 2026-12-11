<!--
@component
The session row menu's Icon submenu: a grid of the icons a session can carry, and a way back
to none.
-->
<script lang="ts">
	import type { MenubarMenuElements } from '@melt-ui/svelte'
	import { X } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import MenuItem from '$lib/components/meltComponents/MenuItem.svelte'
	import { SESSION_ICONS, type SessionIconKey } from './sessionIcons'

	interface Props {
		selected: string | undefined
		onPick: (icon: SessionIconKey | undefined) => void
		meltItem: MenubarMenuElements['item']
		close: (afterClose?: () => void) => void
	}

	let { selected, onPick, meltItem }: Props = $props()

	const entries = Object.entries(SESSION_ICONS) as [
		SessionIconKey,
		(typeof SESSION_ICONS)[SessionIconKey]
	][]
</script>

<div class="p-1.5 w-[11.5rem]">
	<div class="grid grid-cols-6 gap-0.5" role="group" aria-label="Session icon">
		{#each entries as [key, { icon: Icon, label }] (key)}
			<MenuItem
				item={meltItem}
				onClick={() => onPick(key)}
				aiDescription={label}
				class={twMerge(
					'flex items-center justify-center w-7 h-7 rounded text-secondary cursor-pointer',
					'hover:bg-surface-hover data-[highlighted]:bg-surface-hover hover:text-primary',
					selected === key ? 'bg-surface-selected text-primary' : ''
				)}
			>
				<span class="sr-only">{label}</span>
				<span title={label} class="inline-flex"><Icon size={14} /></span>
			</MenuItem>
		{/each}
	</div>
	{#if selected}
		<div class="mt-1 border-t border-border-light pt-1">
			<MenuItem
				item={meltItem}
				onClick={() => onPick(undefined)}
				class="flex flex-row items-center gap-2 w-full px-2 py-1.5 rounded-sm text-xs text-primary cursor-pointer hover:bg-surface-hover data-[highlighted]:bg-surface-hover"
			>
				<X size={14} class="shrink-0" />
				<span>Remove icon</span>
			</MenuItem>
		</div>
	{/if}
</div>
