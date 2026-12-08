<script module lang="ts">
	export const sidebarClasses = {
		text: 'text-secondary text-xs font-normal',
		iconText: 'text-hint',
		selectedText: 'text-emphasis text-xs font-semibold',
		sublabelText: 'text-secondary text-2xs font-normal',
		hoverBg: 'transition-colors hover:bg-surface-hover',
		selectedBg: 'bg-surface-hover'
	}
</script>

<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import Popover from '../Popover.svelte'
	import { createEventDispatcher, untrack } from 'svelte'
	import SideBarNotification from './SideBarNotification.svelte'
	import { conditionalMelt } from '$lib/utils'
	import type { MenubarMenuElements } from '@melt-ui/svelte'
	import { triggerableByAI } from '$lib/actions/triggerableByAI.svelte'
	import { ChevronDown } from 'lucide-svelte'

	interface Props {
		aiId?: string | undefined
		aiDescription?: string | undefined
		/** The click only opens a menu, a drawer or a page for the user: the chat triggers it
		 * without a confirmation card. */
		aiNavigation?: boolean
		label?: string | undefined
		sublabel?: string | undefined
		icon?: any | undefined
		iconClasses?: string | null
		iconProps?: any | null
		isCollapsed: boolean
		disabled?: boolean
		lightMode?: boolean
		stopPropagationOnClick?: boolean
		shortcut?: string
		notificationsCount?: number
		color?: string | null
		trigger?: MenubarMenuElements['trigger'] | undefined
		/** Makes the button an item of an enclosing melt menu, in place of a trigger. */
		item?: MenubarMenuElements['item'] | undefined
		href?: string | undefined
		/** Applied to the button AND to the label, so text sizing reaches the label text. */
		class?: string | undefined
		/** Applied to the button alone — for anything that would be wrong behind the label,
		 *  a background above all. */
		buttonClass?: string | undefined
		// Show a trailing chevron to signal the button opens a dropdown.
		showChevron?: boolean
		// Render the label with stronger weight/size (e.g. the workspace name).
		emphasizeLabel?: boolean
		// Drop the native `title` attributes — for callers that wrap the button
		// in their own hover tooltip.
		disableTitle?: boolean
		// Accessible name when the visible label is absent or only shown some of
		// the time, so the button stays announceable in every state.
		ariaLabel?: string | undefined
		// Classes for the label line only — `class` reaches the button, the label and the
		// sublabel alike, which is the wrong tool for colouring one line of the two.
		labelClass?: string | undefined
		// Draw the colour disc at 20px rather than 26px, for denser rows such as the page header.
		compact?: boolean
	}

	let {
		aiId = undefined,
		aiDescription = undefined,
		aiNavigation = undefined,
		label = undefined,
		sublabel = undefined,
		icon = undefined,
		iconClasses = null,
		iconProps = null,
		isCollapsed,
		disabled = false,
		lightMode = false,
		stopPropagationOnClick = false,
		shortcut = '',
		notificationsCount = 0,
		color = null,
		trigger = undefined,
		item = undefined,
		href = undefined,
		class: classNames = undefined,
		buttonClass = undefined,
		showChevron = false,
		emphasizeLabel = false,
		disableTitle = false,
		ariaLabel = undefined,
		labelClass = undefined,
		compact = false
	}: Props = $props()

	let buttonRef: HTMLButtonElement | HTMLAnchorElement | undefined = $state(undefined)
	const meltElement = $derived(trigger ?? item)

	let dispatch = createEventDispatcher()

	// Dynamic component based on whether href is provided
	const Element = untrack(() => href) ? 'a' : 'button'
</script>

{#if !disabled}
	<Popover
		appearTimeout={0}
		disappearTimeout={0}
		class={compact ? 'w-auto' : 'w-full'}
		disablePopup={!isCollapsed}
		placement="right"
	>
		<svelte:element
			this={Element}
			bind:this={buttonRef}
			use:triggerableByAI={{
				id: aiId,
				description: aiDescription,
				navigation: aiNavigation ?? !!href,
				callback: () => {
					if (buttonRef) {
						buttonRef.click()
					}
				}
			}}
			onclick={href
				? undefined
				: (e) => {
						if (stopPropagationOnClick) e.preventDefault()
						dispatch('click')
					}}
			{href}
			data-light-mode={lightMode}
			class={twMerge(
				'group flex items-center px-2 py-1 font-light rounded-md gap-2',
				compact ? 'w-auto' : 'w-full',
				sidebarClasses.hoverBg,
				'transition-all relative',
				// One height in the rail and the open sidebar, so a row keeps its place in every mode.
				sublabel ? 'h-10' : 'h-[30px]',
				classNames,
				buttonClass
			)}
			use:conditionalMelt={meltElement}
			aria-label={ariaLabel ?? label}
			title={isCollapsed || disableTitle ? undefined : label}
			{...$meltElement}
		>
			{#if icon}
				{@const SvelteComponent = icon}
				{#if color}
					{@const disc = compact ? 20 : 26}
					{@const glyph = compact ? 12 : 16}
					<svg
						width={disc}
						height={disc}
						viewBox="0 0 {disc} {disc}"
						class="flex-shrink-0 {compact ? '-ml-[3px]' : '-ml-[5px]'}"
					>
						<circle cx={disc / 2} cy={disc / 2} r={disc / 2} fill={color} />
						<foreignObject
							x={(disc - glyph) / 2}
							y={(disc - glyph) / 2}
							width={glyph}
							height={glyph}
						>
							<SvelteComponent
								size={glyph}
								class={twMerge(sidebarClasses.iconText, 'transition-colors', iconClasses)}
								{...iconProps}
							/>
						</foreignObject>
					</svg>
				{:else}
					<SvelteComponent
						size={16}
						class={twMerge(
							'flex-shrink-0',
							sidebarClasses.iconText,
							'transition-colors',
							iconClasses
						)}
						{...iconProps}
					/>
				{/if}
			{/if}

			<div class="flex flex-col text-left min-w-0 {compact ? '' : 'grow'}">
				{#if !isCollapsed && label}
					<div
						class={twMerge(
							'whitespace-pre truncate w-full',
							emphasizeLabel ? 'text-primary text-sm font-semibold' : sidebarClasses.text,
							'transition-all',
							classNames,
							labelClass
						)}
						title={disableTitle ? undefined : label}
					>
						{label}
						<span class="pl-2 text-xs text-secondary font-semibold">
							{shortcut}
						</span>
					</div>
				{/if}

				{#if sublabel}
					<div
						class={twMerge(
							'whitespace-pre truncate w-full',
							sidebarClasses.sublabelText,
							'transition-all',
							classNames
						)}
						title={sublabel}>{sublabel}</div
					>
				{/if}
			</div>

			{#if showChevron && !isCollapsed}
				<ChevronDown
					size={14}
					class="flex-shrink-0 text-tertiary transition-colors group-hover:text-secondary"
				/>
			{/if}

			{#if isCollapsed && notificationsCount > 0}
				<div class="absolute top-1 right-1 flex h-fit w-fit">
					<SideBarNotification notificationCount={notificationsCount} small={true} />
				</div>
			{:else if notificationsCount > 0}
				<div class="ml-auto">
					<SideBarNotification notificationCount={notificationsCount} small={false} />
				</div>
			{/if}
		</svelte:element>

		{#snippet text()}
			{#if label}
				{label}
			{/if}
		{/snippet}
	</Popover>
{/if}
