<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import type { DisplayMessage, ToolDisplayMessage } from './shared'
	import ContextElementBadge from './ContextElementBadge.svelte'
	import AssistantMessage from './AssistantMessage.svelte'
	import { getChatViewHost } from './chatViewHost'
	import { Button } from '$lib/components/common'
	import { Pin } from 'lucide-svelte'
	import { isPinnable } from './pinnedMessages'
	import AIChatInput from './AIChatInput.svelte'
	import { createAttachedFileContextElement, type ContextElement } from './context'
	import ToolExecutionDisplay from './ToolExecutionDisplay.svelte'
	import CompactionBoundary from './CompactionBoundary.svelte'
	import ChatEventLine from './ChatEventLine.svelte'
	import { messageDraft, segments } from './chatDraft'
	import { lineCountLabel } from './pasteTokens'
	import ExpandableImage from '$lib/components/common/image/ExpandableImage.svelte'
	import { imageContentKey } from './files/imageFiles'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import FailedMessageNotice from './FailedMessageNotice.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	const chatHost = getChatViewHost()

	// Paths in a message name items the chat's tools reach, so they resolve against the
	// operating workspace, never `workspaceStore`: a fork session leaves the store on the
	// navigated workspace, where a fork-only item resolves to nothing and the rest resolve
	// to a different copy.
	const messageWorkspace = $derived.by(() => {
		// Registers the dependency that `operatingWorkspace`'s own untracked
		// `get(operatingWorkspace)` cannot.
		void $operatingWorkspace
		return chatHost.operatingWorkspace
	})

	// Per-message expand/collapse state for paste chips shown in the bubble.
	let expandedPastes = $state<Set<number>>(new Set())

	function togglePaste(e: MouseEvent, id: number) {
		e.stopPropagation() // don't trigger edit-message on the bubble
		const next = new Set(expandedPastes)
		next.has(id) ? next.delete(id) : next.add(id)
		expandedPastes = next
	}

	interface Props {
		message: DisplayMessage
		messageIndex: number
		editingMessageIndex: number | null
		isLast?: boolean
		showAnswerActions?: boolean
		/** Rendered inside a tool group, which owns the horizontal padding and the preview chip. */
		inGroup?: boolean
		/** The turn's failure is shown after its last row, so not under this user message. */
		errorShownBelow?: boolean
	}

	let {
		message,
		messageIndex,
		editingMessageIndex = $bindable(null),
		isLast = false,
		showAnswerActions = true,
		inGroup = false,
		errorShownBelow = false
	}: Props = $props()

	const showsError = $derived(message.role === 'user' && !!message.error && !errorShownBelow)
	const pinnable = $derived(!!chatHost.supportsPinning && isPinnable(message))
	const pinned = $derived(pinnable && (chatHost.isPinned?.(message) ?? false))

	// The edit box edits a copy of THIS message's original context, not the live
	// selection: chips are one-shot and gone from the selection by edit time, so
	// binding the live selection would show the wrong chips and let a submit send
	// something other than what's displayed. Seeded on entering edit; the user's
	// add/remove here rides along on submit (see restartGeneration).
	let editContext = $state<ContextElement[]>([])

	function editMessage() {
		if (
			!chatHost.supportsMessageEditing ||
			message.role !== 'user' ||
			editingMessageIndex !== null ||
			chatHost.loading
		) {
			return
		}
		editContext = [...(message.contextElements ?? [])]
		editingMessageIndex = messageIndex
	}
</script>

{#if message.role === 'summary'}
	<CompactionBoundary content={message.content} files={message.files} />
{:else if message.role === 'event'}
	<ChatEventLine kind={message.kind} text={message.content} {isLast} />
{:else if message.role === 'user' && message.synthetic}
	<!-- Sent by the chat itself when a background job ends: nothing the user typed, so not a bubble. -->
	<ChatEventLine
		kind="job_finished"
		text={message.content.replace(/\.$/, '')}
		isLast={isLast && !showsError}
	/>
	{#if showsError}
		<FailedMessageNotice
			errorDetail={message.errorDetail}
			workspace={messageWorkspace}
			onRetry={() => chatHost.retryRequest(messageIndex)}
		/>
	{/if}
{:else}
	<div
		class={twMerge(
			'mb-2 min-w-0',
			inGroup && 'mb-1',
			message.role === 'user' && 'mb-6',
			// mt-4, not mt-6: the message above already brings its own mb-2.
			message.role === 'user' && messageIndex > 0 && 'mt-4',
			isLast && '!mb-12',
			message.role !== 'user' || !chatHost.supportsMessageEditing
				? 'cursor-default'
				: 'cursor-pointer'
		)}
		role="button"
		tabindex="0"
		data-chat-message={messageIndex}
		onclick={() => editMessage()}
		onkeydown={() => {}}
	>
		<!-- One wrapping row for every badge on the message: selected context / DOM
		     picks and attached files, side by side. Clicks stay inside the row: the
		     wrapper's click opens edit mode, which would unmount a badge's preview
		     popover the instant it opens. -->
		{#if message.role === 'user' && editingMessageIndex !== messageIndex && ((message.contextElements?.length ?? 0) > 0 || (message.files?.length ?? 0) > 0)}
			<!-- svelte-ignore a11y_no_static_element_interactions -->
			<div
				class="flex flex-row flex-wrap gap-1 mb-1 px-2"
				onclick={(e) => e.stopPropagation()}
				onkeydown={(e) => e.stopPropagation()}
			>
				{#each message.contextElements ?? [] as element}
					<ContextElementBadge contextElement={element} compact />
				{/each}
				<!-- Index in the key: same-named entries can survive in older transcripts. -->
				{#each message.files ?? [] as file, i (`${file.id ?? file.name}:${i}`)}
					<ContextElementBadge
						contextElement={createAttachedFileContextElement(file.name, file.content)}
						compact
					/>
				{/each}
			</div>
		{/if}
		{#if message.role === 'user' && editingMessageIndex === messageIndex}
			<div class="px-2 max-w-lg">
				<AIChatInput
					bind:selectedContext={editContext}
					initialInstructions={message.content}
					initialPastes={message.pastes}
					initialImages={chatHost.storedImages(messageIndex)}
					initialFiles={message.files}
					{editingMessageIndex}
					onClickOutside={() => (editingMessageIndex = null)}
					onKeyDown={(e) => {
						if (e.key === 'Escape') {
							editingMessageIndex = null
						}
					}}
					onEditEnd={() => (editingMessageIndex = null)}
				/>
			</div>
		{:else}
			<!-- Assistant and tool rows carry their own 4px above and below their text, so every
			     pair of consecutive rows sits the same distance apart. -->
			<div
				class={twMerge(
					'text-sm px-2',
					message.role === 'user' && 'py-1',
					message.role === 'tool' && 'text-primary',
					inGroup && 'px-0'
				)}
			>
				{#if message.role === 'assistant'}
					<div class="px-[1px] group/answer"
						><AssistantMessage
							{message}
							workspace={messageWorkspace}
							showActions={showAnswerActions}
							{pinned}
							onTogglePin={pinnable ? () => chatHost.togglePin?.(message) : undefined}
						/></div
					>
				{:else if message.role === 'tool'}
					<div class="px-[1px]"
						><ToolExecutionDisplay
							message={message as ToolDisplayMessage}
							hidePreviewChip={inGroup}
						/></div
					>
				{:else}
					{#if message.role === 'user' && message.images && message.images.length > 0}
						<div class="flex flex-row flex-wrap gap-1.5 mb-1">
							{#each message.images as image, i (i)}
								<ExpandableImage
									src={image.dataUrl}
									alt={image.name ?? 'attached image'}
									class="max-h-40 max-w-[min(20rem,100%)] rounded-lg border border-border-light"
									onOpen={chatHost.openImage
										? () =>
												chatHost.openImage?.(
													{ kind: 'message', hash: imageContentKey(image.dataUrl) },
													image.name ?? 'Image'
												)
										: undefined}
								/>
							{/each}
						</div>
					{/if}
					<!-- Text-free messages show only their context chips / images / file
					     chips — no empty bubble (empty sends require chips, images, or
					     files to go out). -->
					{#if message.content.trim() !== ''}
						<!-- The pin sits under the bubble, outside it: the bubble's own click edits the
						     message. Shown on hover, and kept on show once pinned. Its row takes no
						     height, as under an answer. -->
						<div class="group/user">
							<div
								data-user-bubble={messageIndex}
								class="text-xs px-3 py-2 w-fit max-w-[min(32rem,100%)] bg-surface-accent-selected text-accent rounded-lg relative group break-words"
							>
								{#each segments(messageDraft(message)) as seg}{#if seg.type === 'text'}<span
											class="whitespace-pre-wrap">{seg.value}</span
										>{:else if expandedPastes.has(seg.att.id)}<button
											type="button"
											class="my-0.5 px-1.5 py-0.5 rounded bg-surface-secondary text-secondary text-2xs"
											onclick={(e) => togglePaste(e, seg.att.id)}
											>{lineCountLabel(seg.att.lines)} · click to collapse</button
										><span class="block whitespace-pre-wrap mt-1">{seg.att.content}</span
										>{:else}<button
											type="button"
											class="px-1.5 py-0.5 rounded bg-surface-secondary text-secondary text-2xs"
											onclick={(e) => togglePaste(e, seg.att.id)}
											>Pasted {lineCountLabel(seg.att.lines)} · click to expand</button
										>{/if}{/each}
							</div>
							{#if pinnable}
								<!-- svelte-ignore a11y_no_static_element_interactions -->
								<div
									class={twMerge(
										'flex items-center h-4 mt-1 -mb-5 transition-opacity duration-150',
										pinned
											? 'opacity-100'
											: 'opacity-0 group-hover/user:opacity-100 focus-within:opacity-100'
									)}
									onclick={(e) => e.stopPropagation()}
									onkeydown={(e) => e.stopPropagation()}
								>
									<Button
										variant="subtle"
										unifiedSize="xs"
										iconOnly
										title={pinned ? 'Unpin' : 'Pin to this session'}
										startIcon={{
											icon: Pin,
											classes: pinned ? 'text-blue-600 dark:text-blue-400' : ''
										}}
										onClick={() => chatHost.togglePin?.(message)}
										wrapperClasses="-ml-1"
										btnClasses="h-4"
									/>
								</div>
							{/if}
						</div>
					{/if}
				{/if}
			</div>
		{/if}
	</div>
	{#if message.role === 'user' && showsError}
		<FailedMessageNotice
			errorDetail={message.errorDetail}
			workspace={messageWorkspace}
			onRetry={() => chatHost.retryRequest(messageIndex)}
		/>
	{/if}
{/if}
