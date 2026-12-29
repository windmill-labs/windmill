<script lang="ts">
	import { ArrowUp, MessagesSquare } from 'lucide-svelte'
	import { twMerge } from 'tailwind-merge'
	import { Button } from '$lib/components/common'
	import autosize from '$lib/autosize'
	import type { Snippet } from 'svelte'
	import {
		CHAT_INPUT_PADDING,
		composerBoxClass,
		COMPOSER_FIELD_RESET,
		HERO_BOX_CLASS,
		type ComposerSelection
	} from './composerBox'

	/**
	 * The chat composer's box, drawn while the chat code loads. It must import nothing of
	 * AIChat's: it exists so the page can show and type into the composer before that code
	 * arrives. The host passes `value` and the last selection to the real composer when it mounts.
	 */
	let {
		value = $bindable(),
		placeholder,
		disabled = false,
		autofocus = false,
		onSelectionChange,
		onCompositionChange,
		onSend,
		toolbar,
		oneLine
	}: {
		value: string
		placeholder?: string
		disabled?: boolean
		autofocus?: boolean
		/** The caret while the field has focus, undefined once the user moves to another element. */
		onSelectionChange?: (selection: ComposerSelection | undefined) => void
		/** Whether an IME composition is in progress: replacing the field then would lose it. */
		onCompositionChange?: (composing: boolean) => void
		/** Draws the box that opens a session (AIChatInput's `hero`), its controls row in the box. */
		toolbar?: Snippet
		/** Draws that box as Home rests it instead: one row, the field then these controls. */
		oneLine?: Snippet
		/** Enter and the send button, for a host that can send before the chat loads. */
		onSend?: () => void
	} = $props()

	let field: HTMLTextAreaElement | undefined = $state()
	export function focus() {
		field?.focus()
	}
	const hero = $derived(!!toolbar || !!oneLine)
	const canSend = $derived(!!onSend && !disabled && value.trim() !== '')

	function trackSelection(e: Event & { currentTarget: HTMLTextAreaElement }) {
		onSelectionChange?.({
			start: e.currentTarget.selectionStart,
			end: e.currentTarget.selectionEnd
		})
	}
</script>

{#snippet sendButton(size: 'sm' | 'md')}
	<Button
		variant={canSend ? 'accent' : 'subtle'}
		unifiedSize={size}
		iconOnly
		title="Send"
		startIcon={{ icon: ArrowUp }}
		disabled={!canSend}
		onClick={() => onSend?.()}
	/>
{/snippet}

<div class="relative mt-1">
	<div
		class={twMerge(
			composerBoxClass(disabled),
			hero && HERO_BOX_CLASS,
			oneLine && 'flex flex-row items-center'
		)}
	>
		{#if oneLine}
			<!-- ContextTextarea's chat icon: the slot is the field's first text line. -->
			<span class="flex items-center h-5 mt-[13px] ml-4 shrink-0 self-start">
				<MessagesSquare size={16} class="text-ai" />
			</span>
		{/if}
		<div class="relative w-full {oneLine ? 'flex-1 min-w-0' : ''}">
			<!-- Text metrics match ContextTextarea's `.textarea-input`, so the swap moves nothing. -->
			<textarea
				bind:this={field}
				{@attach (node) => {
					if (autofocus) node.focus()
				}}
				bind:value
				use:autosize={toolbar ? { maxHeight: 160, minHeight: 56 } : { maxHeight: '40vh' }}
				rows={1}
				{placeholder}
				{disabled}
				class={twMerge(
					'w-full resize-none overflow-clip whitespace-pre-wrap break-words text-xs leading-[1.72] min-h-[1.9rem]',
					COMPOSER_FIELD_RESET,
					CHAT_INPUT_PADDING,
					toolbar && '!pl-4 !pr-4 !pt-3 !pb-1',
					oneLine && 'no-default-style block !pl-2 !pr-2 !py-3 !leading-5'
				)}
				onfocus={trackSelection}
				oninput={trackSelection}
				onselect={trackSelection}
				onkeyup={trackSelection}
				onpointerup={trackSelection}
				onblur={(e) => {
					// Unmounting the focused field blurs it, while still connected; that is the hand-off,
					// not the user leaving. The field is detached by the time a microtask runs. A window
					// blur leaves the field the active element, so it is not the user leaving either.
					const field = e.currentTarget
					queueMicrotask(() => {
						if (field.isConnected && document.activeElement !== field) {
							onSelectionChange?.(undefined)
						}
					})
				}}
				oncompositionstart={() => onCompositionChange?.(true)}
				oncompositionend={() => onCompositionChange?.(false)}
				onkeydown={(e) => {
					// Without `onSend`, Enter must still not add a newline to the draft: it sends in the
					// real composer.
					if (e.key !== 'Enter' || e.shiftKey || e.isComposing) return
					e.preventDefault()
					if (canSend) onSend?.()
				}}
			></textarea>
			{#if !hero}
				<div class="absolute bottom-1 right-1">
					{@render sendButton('md')}
				</div>
			{/if}
		</div>
		{#if toolbar}
			<div class="flex flex-row items-center gap-1.5 px-3 pb-1.5">
				<div class="flex-1 min-w-0">{@render toolbar()}</div>
				{@render sendButton('sm')}
			</div>
		{:else if oneLine}
			<div class="flex flex-row items-center gap-1 pr-3 shrink-0">
				{@render oneLine()}
				{@render sendButton('sm')}
			</div>
		{/if}
	</div>
</div>
