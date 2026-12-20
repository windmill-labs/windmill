<script lang="ts">
	import { createDialogFocus } from '$lib/attachments/focusDialog'
	import { classNames, type IconType } from '$lib/utils'
	import ConditionalPortal from '$lib/components/common/drawer/ConditionalPortal.svelte'
	import {
		getOverlayHost,
		overlayHostActive,
		overlayStack,
		overlayShown
	} from '$lib/components/common/overlayHost.svelte'
	import { createEventDispatcher, untrack, type Snippet } from 'svelte'
	import { fade } from 'svelte/transition'
	import Button from '../button/Button.svelte'
	import { AlertTriangle, CornerDownLeft, Info, Loader2, RefreshCcw } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'

	type Props = {
		title: string
		confirmationText: string
		keyListen?: boolean
		loading?: boolean
		/** Blocks confirming (button and Enter) while a required choice in `children` is unmade. */
		confirmDisabled?: boolean
		open?: boolean
		type?: 'danger' | 'reload' | 'info'
		showIcon?: boolean
		id?: string
		trashbin?: boolean
		/** Tailwind z-index class for the modal root. Override to stack this modal
		 * above another modal that's already open (both default to `z-[9999]`). */
		zIndexClass?: string
		/** Render into `body` instead of where this component sits. Needed when an ancestor
		 * creates a stacking context the dialog has to escape — a drawer paints over the page
		 * whatever the dialog's z-index, and a `transform`, `filter` or `overflow` on the way
		 * up confines it. Off by default: it moves the dialog out of its DOM position, so opt
		 * in per call site rather than assuming every caller wants it. */
		alwaysPortal?: boolean
		/** For a notice with nothing to decide: the confirm button is the only one. */
		hideCancel?: boolean
		/** A third way out, drawn between Cancel and the confirm button. */
		extraAction?: Snippet
		cancelVariant?: 'default' | 'subtle'
		/** Drawn before the confirm button's label. */
		confirmIcon?: IconType
		children?: Snippet
		onConfirmed?: () => void | Promise<void>
		onCanceled?: () => void
	}

	const {
		title,
		confirmationText,
		keyListen = true,
		loading = false,
		confirmDisabled = false,
		open = false,
		type: _type,
		showIcon = true,
		id,
		trashbin = false,
		zIndexClass = 'z-[9999]',
		alwaysPortal = false,
		hideCancel = false,
		extraAction,
		cancelVariant = 'default',
		confirmIcon,
		children,
		onConfirmed,
		onCanceled
	}: Props = $props()
	const type = $derived(_type ?? 'danger')

	// Anchored to the enclosing pane when there is one (see overlayHost): portalled into it
	// and positioned against it, so the dialog covers that pane rather than the whole app.
	// Both halves are required — `absolute` resolves against the nearest positioned DOM
	// ancestor, which without the portal is whatever box the caller happens to sit in.
	const overlayHost = getOverlayHost()
	const hostEl = $derived(overlayHost?.el())
	const posClass = $derived(hostEl ? 'absolute' : 'fixed')

	const hostActive = overlayHostActive()
	const shown = overlayShown()

	const dispatch = createEventDispatcher()

	// Editors and enclosing drawers must yield their shortcuts while a confirmation is open.
	const stack = overlayStack()
	const confirmationId = $props.id()
	const topmost = () => stack.val.at(-1) === confirmationId
	const focusDialog = createDialogFocus(() => hostActive() && topmost())
	function registerDialog() {
		untrack(() => stack.val.push(confirmationId))
		return () => {
			stack.val = stack.val.filter((id) => id !== confirmationId)
		}
	}
	let dialog: HTMLDivElement | undefined = $state()
	let extraActionEl = $state<HTMLElement>()

	function onKeyDown(event: KeyboardEvent) {
		// Hidden hosts stay mounted and still receive window keys — see overlayHost.
		if (!hostActive()) return
		if (open && keyListen && topmost()) {
			// Only intercept Enter/Escape (without modifiers) so shortcuts like
			// Cmd/Ctrl+C and Cmd/Ctrl+V keep working inside the modal.
			if (event.metaKey || event.ctrlKey || event.altKey) {
				if (
					event.key === 'Enter' &&
					event.target instanceof HTMLButtonElement &&
					dialog?.contains(event.target)
				)
					event.preventDefault()
				return
			}
			const popover = (event.target as HTMLElement | null)?.closest?.('[data-popover]')
			// Content carries no `aria-controls`; a trigger's resolves only while its content is
			// mounted, which is the only reliable open/closed signal — the trigger's own aria state
			// is stale because visibility is driven outside melt.
			const controls = popover?.getAttribute('aria-controls')
			const popoverOpen = !!popover && (!controls || !!document.getElementById(controls))

			switch (event.key) {
				// Both keys are gated on the same state as the button they stand for, which is why
				// they swallow the event first and only then decide. Ungated, Enter re-enters an
				// in-flight confirm and Escape dismisses the modal out from under one — leaving the
				// action to finish against a caller that believes it was cancelled.
				case 'Enter':
					// A popover needs Enter both to open from its trigger and to choose from its
					// content, so leave it alone whether or not it is open.
					if (popover) return
					// A focused action owns Enter. Confirming here would turn Cancel into Delete.
					if (extraActionEl?.contains(event.target as Node)) return
					if (
						event.target instanceof Element &&
						dialog?.contains(event.target) &&
						event.target.closest('button, a[href], textarea, [contenteditable="true"]')
					)
						return
					event.stopPropagation()
					event.preventDefault()
					if (event.repeat || loading || confirmDisabled) break
					dispatch('confirmed')
					onConfirmed?.()
					break
				case 'Escape':
					// Only an open popover has something to dismiss; on a closed trigger Escape is
					// still the dialog's.
					if (popoverOpen) return
					event.stopPropagation()
					event.preventDefault()
					if (loading) break
					dispatch('canceled')
					onCanceled?.()
					break
			}
		}
	}
	function fadeFast(node: HTMLElement) {
		return fade(node, { duration: 100 })
	}

	const theme = {
		danger: {
			Icon: AlertTriangle,
			classes: {
				icon: 'text-red-500 dark:text-red-400',
				iconWrapper: 'bg-red-100 dark:bg-red-800/50'
			}
		},

		reload: {
			Icon: RefreshCcw,
			classes: {
				icon: 'text-blue-700 dark:text-blue-300',
				iconWrapper: 'bg-blue-100 dark:bg-blue-800/50'
			}
		},

		// Neutral, affirmative confirmation (non-destructive) — e.g. proceeding with
		// an import. The confirm button stays a plain accent (see `destructive` below).
		info: {
			Icon: Info,
			classes: {
				icon: 'text-blue-700 dark:text-blue-300',
				iconWrapper: 'bg-blue-100 dark:bg-blue-800/50'
			}
		}
	} satisfies { [type in typeof type]: any }
	const Icon = $derived(theme[type].Icon ?? AlertTriangle)
</script>

<svelte:window onkeydowncapture={onKeyDown} />

<ConditionalPortal
	condition={alwaysPortal || !!hostEl}
	target={hostEl}
	class={hostEl ? 'contents' : undefined}
>
	{#if open && shown()}
		<div
			transition:fadeFast|local
			class={twMerge(posClass, 'top-0 bottom-0 left-0 right-0', zIndexClass)}
			role="dialog"
			aria-label={title}
			aria-modal={!hostEl}
			bind:this={dialog}
			tabindex="-1"
			{@attach registerDialog}
			{@attach focusDialog}
			{id}
		>
			<div
				class={classNames(
					posClass,
					'inset-0 bg-gray-500 bg-opacity-75 transition-opacity',
					open ? 'ease-out duration-300 opacity-100' : 'ease-in duration-200 opacity-0'
				)}
			></div>

			<div class="{posClass} inset-0 z-10 overflow-y-auto">
				<div class="flex min-h-full items-center justify-center p-4">
					<div
						class={classNames(
							// `w-full max-w-lg` unprefixed, not `sm:`-only: below 640px the panel would
							// otherwise be sized by its content's min-content width, and since the
							// wrapper centres it without scrolling, anything wider than the viewport
							// gets clipped on both sides with the left half unreachable.
							'relative transform overflow-hidden rounded-lg bg-surface px-4 pt-5 pb-4 text-left shadow-xl transition-all w-full max-w-lg sm:my-8 sm:p-6',
							open
								? 'ease-out duration-300 opacity-100 translate-y-0 sm:scale-100'
								: 'ease-in duration-200 opacity-0 translate-y-4 sm:translate-y-0 sm:scale-95'
						)}
					>
						<div class="flex">
							{#if showIcon}
								<!-- shrink-0: the badge is a flex item whose min-content width is the
								     24px icon, so without it a narrow dialog squeezes the circle into a
								     24x48 oval instead of wrapping the text beside it. -->
								<div
									class={`flex h-12 w-12 shrink-0 items-center justify-center rounded-full ${theme[type].classes.iconWrapper}`}
								>
									<Icon class={theme[type].classes.icon} />
								</div>
							{/if}
							<!-- min-w-0: `flex-1` alone keeps `min-width: auto`, so a body containing
							     one long unbreakable string (a path list, a URL) sizes this column by
							     that string and pushes it out of the panel — and any `truncate` inside
							     never engages. -->

							<div class={twMerge('ml-0 text-left flex-1 min-w-0', showIcon ? 'ml-4' : '')}>
								<h3 class="text-lg font-medium text-primary">
									{title}
								</h3>
								<div class="mt-2 text-sm text-secondary">
									{@render children?.()}
								</div>
								{#if trashbin}
									<p class="mt-3 text-xs text-tertiary"
										>This item will be moved to the trashbin and can be restored by a workspace
										admin within 3 days.</p
									>
								{/if}
							</div>
						</div>
						<div class="mt-4 flex items-center justify-end gap-2">
							{#if !hideCancel}
								<Button
									disabled={loading}
									on:click={() => (dispatch('canceled'), onCanceled?.())}
									variant={cancelVariant}
									unifiedSize="sm"
									shortCut={{ key: 'Esc', hide: !keyListen, withoutModifier: true }}
								>
									Cancel
								</Button>
							{/if}
							{#if extraAction}
								<div bind:this={extraActionEl}>{@render extraAction()}</div>
							{/if}
							<Button
								disabled={loading || confirmDisabled}
								on:click={() => (dispatch('confirmed'), onConfirmed?.())}
								unifiedSize="sm"
								shortCut={{ Icon: CornerDownLeft, hide: !keyListen, withoutModifier: true }}
								variant="accent"
								destructive={type === 'danger'}
								startIcon={confirmIcon && !loading ? { icon: confirmIcon } : undefined}
							>
								{#if loading}
									<Loader2 class="animate-spin" />
								{/if}
								<span class="min-w-20">{confirmationText} </span>
							</Button>
						</div>
					</div>
				</div>
			</div>
		</div>
	{/if}
</ConditionalPortal>
