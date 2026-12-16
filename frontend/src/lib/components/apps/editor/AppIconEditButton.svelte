<!--
@component
An app's icon in its editor's header, before the summary: shows a pen on hover and opens the
icon setting on click. An app without an icon shows its kind glyph in the same place.
-->
<script lang="ts">
	import { Pencil } from 'lucide-svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import WorkspaceItemKindIcon from '$lib/components/WorkspaceItemKindIcon.svelte'
	import AppIconBadge from '$lib/components/apps/AppIconBadge.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import type { AppIcon } from '$lib/components/apps/appIcon'
	import AppIconSetting from './AppIconSetting.svelte'

	let {
		icon = $bindable(),
		path,
		workspace,
		size = 18
	}: {
		icon: AppIcon | undefined
		path: string
		/** Where the app lives; the operating workspace when absent. */
		workspace?: string
		size?: number
	} = $props()

	const operatingWorkspace = useOperatingWorkspace()
	const ws = $derived(workspace ?? $operatingWorkspace ?? '')
	let open = $state(false)
	const label = $derived(icon ? 'Change the app icon' : 'Add an app icon')
	let triggerEl: HTMLElement | undefined = $state()

	// A click outside that closes the popover keeps the focus it gave, such as the summary field the
	// icon sits in; only a close from inside the popover (Escape) returns it to the icon.
	function keepOutsideFocus(): HTMLElement | null {
		const active = document.activeElement as HTMLElement | null
		if (active && active !== document.body && !active.closest('[data-melt-popover-content]')) {
			return active
		}
		return triggerEl?.closest('button') ?? null
	}
</script>

<Popover
	bind:isOpen={open}
	placement="bottom-start"
	class="flex shrink-0"
	contentClasses="p-4"
	triggerAttrs={{ title: label, 'aria-label': label }}
	usePointerDownOutside
	disableFocusTrap
	closeFocus={keepOutsideFocus}
>
	{#snippet trigger()}
		<span
			bind:this={triggerEl}
			class="group/icon relative flex shrink-0 items-center justify-center"
			style="width: {size}px; height: {size}px"
		>
			{#if icon}
				<AppIconBadge {icon} workspace={ws} {path} {size}>
					{#snippet fallback()}<WorkspaceItemKindIcon kind="app" {size} />{/snippet}
				</AppIconBadge>
			{:else}
				<!-- The badge's shape, in grey, so the place reads as an icon to set. -->
				<span
					class="flex shrink-0 items-center justify-center rounded-[22%] bg-surface-secondary"
					style="width: {size}px; height: {size}px"
				>
					<WorkspaceItemKindIcon kind="app" size={size - 2 * Math.round(size * 0.17)} />
				</span>
			{/if}
			<span
				class="absolute inset-0 flex items-center justify-center rounded-[22%] bg-surface/85 transition-opacity {open
					? 'opacity-100'
					: 'opacity-0 group-hover/icon:opacity-100'}"
				aria-hidden="true"
			>
				<Pencil size={Math.min(14, Math.round(size * 0.65))} class="text-emphasis" />
			</span>
		</span>
	{/snippet}
	{#snippet content()}
		<div class="w-[360px]">
			<AppIconSetting bind:icon workspace={ws} {path} />
		</div>
	{/snippet}
</Popover>
