<script lang="ts" generics="T">
	import type { Snippet } from 'svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import SessionStatusToken, { TOKEN_TRIGGER_CLASS } from './SessionStatusToken.svelte'
	import { isNewTabClick } from '$lib/navigation'
	import { Button } from '$lib/components/common'

	// Shared shell for the session status-line popovers (Edits / Artifacts / Jobs):
	// one trigger token, one header, one keyboard-navigable row list — so styling
	// and behavior improvements land on all three segments at once.
	let {
		open = $bindable(),
		label,
		title,
		items,
		itemKey,
		onPick,
		itemHref,
		rowTitle,
		itemDisabled,
		row,
		status,
		actions,
		actionsShown,
		footer,
		separatorAfter,
		customTrigger,
		ariaLabel,
		triggerClass = TOKEN_TRIGGER_CLASS,
		placement = 'top-start',
		closeOnOtherPopoverOpen = true,
		usePointerDownOutside = false,
		widthClass = 'w-80',
		maxHeightClass = 'max-h-[min(10rem,50vh)]',
		inline = undefined,
		inlineLimit = undefined
	}: {
		/** Whether the popover is open. The panel's lists have no popover, and pass none. */
		open?: boolean
		/** Trigger token text; also the default aria-label. */
		label: string
		/** Header line above the list ("… this session"). */
		title: string
		items: T[]
		itemKey: (item: T) => string
		/** Primary row activation; the popover closes itself first. */
		onPick: (item: T, e: MouseEvent) => void
		/** Makes a row a link opening this URL in a new tab, which middle and ⌘/Ctrl-click keep
		 * doing; on a plain click `onPick` may `preventDefault()` to open it in place instead. */
		itemHref?: (item: T) => string | undefined
		rowTitle?: (item: T) => string
		/** A row that does nothing when picked: drawn dimmed, without hover, and ignored on click.
		 * It stays focusable so arrow keys still reach it and its `rowTitle` can say why. */
		itemDisabled?: (item: T) => boolean
		/** Content of the row's primary button. */
		row: Snippet<[T]>
		/** What ends the row's primary button: a badge, a time. In the panel the row's actions
		 * take its place under the pointer, so the row keeps one trailing box. */
		status?: Snippet<[T]>
		/** Trailing per-row action buttons (outside the primary button). */
		actions?: Snippet<[T]>
		/** In the panel, when a row's actions show: under the pointer in place of its status
		 * (the default), always for a row that waits on one of them, never for a row that has
		 * none. */
		actionsShown?: (item: T) => 'hover' | 'always' | 'never'
		/** Below the list: pinned under the scrolling list of a popover, where giving it
		 * `data-status-row` joins the arrow-key order as the last stop. */
		footer?: Snippet
		/** Closes a pinned group after this row, as a pane edge rather than a hairline —
		 * rows are otherwise unruled, so a 1px line would read as a row border. */
		separatorAfter?: (item: T, index: number) => boolean
		/** Replaces the default SessionStatusToken trigger. */
		customTrigger?: Snippet
		ariaLabel?: string
		/** Full class of the popover trigger (defaults to the token chrome). */
		triggerClass?: string
		placement?: 'top-start' | 'top-end'
		closeOnOtherPopoverOpen?: boolean
		usePointerDownOutside?: boolean
		widthClass?: string
		maxHeightClass?: string
		/** Draws the rows and the footer in place, for the session panel, with no trigger and
		 * no popover; `open` is then unused. */
		inline?: boolean
		/** Inline, the rows drawn before a "Show more" toggle reveals the rest. */
		inlineLimit?: number
	} = $props()

	let showAll = $state(false)
	const limited = $derived(
		inline && inlineLimit !== undefined && items.length > inlineLimit && !showAll
	)
	const shownItems = $derived(limited ? items.slice(0, inlineLimit) : items)

	function pick(item: T, e: MouseEvent) {
		if (!inline) open = false
		onPick(item, e)
	}

	// Roving focus over the rows' primary buttons.
	let listRoot = $state<HTMLDivElement | undefined>(undefined)

	function rowButtons(): HTMLElement[] {
		return listRoot
			? Array.from(
					listRoot.querySelectorAll<HTMLElement>('button[data-status-row], a[data-status-row]')
				)
			: []
	}

	function focusAt(index: number) {
		const buttons = rowButtons()
		if (buttons.length === 0) return
		const wrapped = ((index % buttons.length) + buttons.length) % buttons.length
		buttons[wrapped]?.focus()
	}

	function handleListKeydown(e: KeyboardEvent) {
		if (e.key !== 'ArrowDown' && e.key !== 'ArrowUp' && e.key !== 'Home' && e.key !== 'End') {
			return
		}
		const buttons = rowButtons()
		if (buttons.length === 0) return
		// The active element may be a row's trailing action button: resolve to its
		// row so vertical navigation moves rows, not focusables.
		const active = document.activeElement as HTMLElement | null
		const current = buttons.findIndex((b) => b === active || b.parentElement?.contains(active))
		e.preventDefault()
		if (e.key === 'ArrowDown') focusAt(current < 0 ? 0 : current + 1)
		else if (e.key === 'ArrowUp') focusAt(current < 0 ? buttons.length - 1 : current - 1)
		else if (e.key === 'Home') focusAt(0)
		else if (e.key === 'End') focusAt(buttons.length - 1)
	}
</script>

{#snippet list()}
	<div class="flex {inline ? 'w-full' : widthClass} flex-col text-xs">
		{#if !inline}
			<div class="px-3 pt-2 pb-0.5 text-2xs text-hint">{title}</div>
		{/if}
		<!-- svelte-ignore a11y_no_static_element_interactions (keydown only routes arrows to the row buttons) -->
		<div class="flex min-h-0 flex-col" bind:this={listRoot} onkeydown={handleListKeydown}>
			<div role="list" class={inline ? '' : `${maxHeightClass} overflow-y-auto py-1`}>
				{#each shownItems as item, index (itemKey(item))}
					{@const disabled = itemDisabled?.(item) ?? false}
					{@const href = disabled ? undefined : itemHref?.(item)}
					{@const shown = actions ? (actionsShown?.(item) ?? 'hover') : 'never'}
					<div
						class="group/row flex items-center gap-2 py-1 {inline
							? '-mx-2 rounded-md px-2'
							: 'pl-3 pr-2'} {disabled
							? 'opacity-60 has-[:focus-visible]:bg-surface-hover'
							: inline
								? 'hover:bg-surface-hover has-[:focus-visible]:bg-surface-hover'
								: 'hover:bg-surface-hover focus-within:bg-surface-hover'}"
						role="listitem"
					>
						<svelte:element
							this={href ? 'a' : 'button'}
							type={href ? undefined : 'button'}
							role={href ? 'link' : 'button'}
							{href}
							target={href ? '_blank' : undefined}
							rel={href ? 'noopener' : undefined}
							data-status-row
							aria-disabled={disabled || undefined}
							class="flex min-w-0 flex-1 items-center gap-2 text-left font-normal focus:outline-none text-[color:inherit] {disabled
								? 'cursor-default'
								: ''}"
							title={rowTitle?.(item)}
							onclick={(e: MouseEvent) => {
								if (disabled) return
								if (href && isNewTabClick(e)) return
								pick(item, e)
							}}
						>
							{@render row(item)}
							{#if status && (!inline || shown === 'never')}
								{@render status(item)}
							{/if}
						</svelte:element>
						{#if inline && actions && shown !== 'never'}
							<!-- One box for the status and the actions, as wide as the wider of the two, so
							     the label before it does not move when one replaces the other. -->
							<div class="grid shrink-0 items-center justify-items-end">
								{#if status && shown === 'hover'}
									<div
										class="col-start-1 row-start-1 flex items-center gap-2 group-hover/row:invisible group-has-[:focus-visible]/row:invisible"
									>
										{@render status(item)}
									</div>
								{/if}
								<div
									class="col-start-1 row-start-1 items-center gap-1.5 {shown === 'hover'
										? 'hidden group-hover/row:flex group-has-[:focus-visible]/row:flex'
										: 'flex'}"
								>
									{@render actions(item)}
								</div>
							</div>
						{:else if !inline && actions}
							<div class="flex shrink-0 items-center gap-1.5">
								{@render actions(item)}
							</div>
						{/if}
					</div>
					{#if separatorAfter?.(item, index)}
						<!-- Full-bleed and outside the row: a divider inside it would land in the
						     row's button and take its hover. role=presentation keeps the list's
						     children listitems for assistive tech. -->
						<div class="my-1 border-b-2 border-border-light" role="presentation"></div>
					{/if}
				{/each}
			</div>
			{#if footer && !inline}
				<div class="shrink-0 border-t py-1">
					{@render footer()}
				</div>
			{/if}
		</div>
	</div>
{/snippet}

{#if inline}
	<div class="flex flex-col">
		{@render list()}
		{#if inlineLimit !== undefined && items.length > inlineLimit}
			<div class="flex">
				<Button
					variant="subtle"
					unifiedSize="xs"
					onClick={() => (showAll = !showAll)}
					btnClasses="h-auto px-0 py-1 text-2xs font-normal text-secondary bg-transparent hover:bg-transparent hover:text-primary"
				>
					{showAll ? 'Show less' : `Show ${items.length - inlineLimit} more`}
				</Button>
			</div>
		{/if}
		{#if footer}
			<div class="pt-1">{@render footer()}</div>
		{/if}
	</div>
{:else}
	<Popover
		bind:isOpen={open}
		{placement}
		enableFlyTransition
		{closeOnOtherPopoverOpen}
		{usePointerDownOutside}
		class={triggerClass}
		contentClasses="!bg-surface"
		triggerAttrs={{ 'aria-label': ariaLabel ?? label, 'aria-haspopup': 'dialog' }}
	>
		{#snippet trigger()}
			{#if customTrigger}
				{@render customTrigger()}
			{:else}
				<SessionStatusToken {label} expanded={open} />
			{/if}
		{/snippet}

		{#snippet content()}
			{@render list()}
		{/snippet}
	</Popover>
{/if}
