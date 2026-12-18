<script lang="ts">
	import { MessageSquare, PinOff } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import { getAiChatManager } from '$lib/components/copilot/chat/aiChatManagerContext'
	import { pinText, type PinnedMessage } from '$lib/components/copilot/chat/pinnedMessages'

	let {
		onJump
	}: {
		/** Scrolls the transcript to the pin's message. False when it is no longer there. */
		onJump: (pin: PinnedMessage) => boolean
	} = $props()

	const aiChatManager = getAiChatManager()
	const pins = $derived(aiChatManager.pinnedMessages)

	// The first few only, so the pins leave room for the edits, artifacts and jobs below them.
	const SHOWN = 3
	let showAll = $state(false)
	const shownPins = $derived(showAll ? pins : pins.slice(0, SHOWN))

	// A pin whose message left the transcript (compacted, or rewound past) cannot be jumped
	// to, so its row opens to the full text instead.
	let expandedId = $state<string | undefined>(undefined)

	function pick(pin: PinnedMessage) {
		if (onJump(pin)) return
		expandedId = expandedId === pin.id ? undefined : pin.id
	}

	// Markdown read as a line of text: the row is a reminder of the message, not a rendering.
	function preview(pin: PinnedMessage): string {
		return (
			pinText(pin)
				.replace(/```[\s\S]*?```/g, ' [code] ')
				// Horizontal rules and table separator rows carry no words.
				.replace(/^\s*([-*_]\s*){3,}$/gm, '')
				.replace(/^\s*\|?(\s*:?-+:?\s*\|)+\s*:?-*:?\s*$/gm, '')
				.replace(/^\s*((#+|>)\s*|([-+]|\d+\.)\s+)/gm, '')
				.replace(/\s*\|\s*/g, ' ')
				.replace(/[*`]/g, '')
				.replace(/\s+/g, ' ')
				.trim()
		)
	}
</script>

{#if pins.length > 0}
	<ul class="flex flex-col text-xs" aria-label="Pinned messages">
		{#each shownPins as pin (pin.id)}
			<li
				class="group/pin relative -mx-2 flex rounded-md px-2 py-1.5 hover:bg-surface-hover has-[:focus-visible]:bg-surface-hover"
			>
				<Button
					variant="subtle"
					unifiedSize="xs"
					title="Go to this message"
					onClick={() => pick(pin)}
					wrapperClasses="min-w-0 flex-1"
					btnClasses="h-auto min-w-0 items-start justify-start gap-2 p-0 text-left text-xs font-normal bg-transparent hover:bg-transparent focus-visible:ring-0"
				>
					<MessageSquare size={12} class="mt-0.5 shrink-0 text-tertiary" />
					<span
						class="min-w-0 flex-1 break-words text-primary {expandedId === pin.id
							? 'whitespace-pre-wrap'
							: 'line-clamp-2'}"
					>
						{#if pin.role === 'user'}<span class="font-semibold text-emphasis">You:</span
							>&nbsp;{/if}{expandedId === pin.id ? pinText(pin) : preview(pin)}
					</span>
				</Button>
				<!-- Two layers: the card's own colour hides the text under the buttons, and the
					     hover tint over it keeps that patch the colour of the row. -->
				<div
					class="absolute right-1 top-1 hidden rounded-md bg-surface-tertiary group-hover/pin:block group-has-[:focus-visible]/pin:block"
				>
					<div class="flex items-center rounded-md bg-surface-hover">
						<Button
							variant="subtle"
							unifiedSize="xs"
							iconOnly
							title="Unpin"
							startIcon={{ icon: PinOff }}
							onClick={() => aiChatManager.unpinMessage(pin.id)}
						/>
					</div>
				</div>
			</li>
		{/each}
		{#if pins.length > SHOWN}
			<li class="flex">
				<Button
					variant="subtle"
					unifiedSize="xs"
					onClick={() => (showAll = !showAll)}
					btnClasses="h-auto px-0 py-1 text-2xs font-normal text-secondary bg-transparent hover:bg-transparent hover:text-primary"
				>
					{showAll ? 'Show less' : `Show ${pins.length - SHOWN} more`}
				</Button>
			</li>
		{/if}
	</ul>
{/if}
