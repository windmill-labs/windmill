<script lang="ts">
	import AIChatDisplay from './AIChatDisplay.svelte'
	import { untrack } from 'svelte'
	import { type ScriptLang } from '$lib/gen'
	import { aiUserDisabled, dbSchemas, userStore, workspaceStore } from '$lib/stores'
	import { AIMode } from './AIChatManager.svelte'
	import { getAiChatManager } from './aiChatManagerContext'

	const aiChatManager = getAiChatManager()
	import { SUPPORTED_CHAT_SCRIPT_LANGUAGES } from './script/core'
	import type { ComposerSelection } from './composerBox'
	import { overlayHostActive } from '$lib/components/common/overlayHost.svelte'

	let {
		hideHeader = false,
		hideModeSelector = false,
		forceDisabled = false,
		forceDisabledMessage = '',
		wideLayout = false,
		stickyUserMessage = false,
		emptyHint,
		starter = undefined,
		onSent = undefined,
		inputPreface,
		actingOn,
		workModeLock = undefined,
		initialInstructions = undefined,
		onDraftChange = undefined,
		initialAttachments = undefined,
		onAttachmentsChange = undefined,
		placeholder = undefined
	}: {
		hideHeader?: boolean
		hideModeSelector?: boolean
		// External "you can't type here" override. Used by sessions when
		// the session's committed workspace was deleted/archived so the
		// chat is effectively read-only until the user moves or discards
		// the session. Wins over the internal disabled derivation.
		forceDisabled?: boolean
		forceDisabledMessage?: string
		// Forwarded to AIChatDisplay. When true, the messages / input
		// columns are centered in a max-w-3xl px-8 box. Sessions opt
		// in; the narrow global-chat panel leaves it off.
		wideLayout?: boolean
		stickyUserMessage?: boolean
		emptyHint?: import('svelte').Snippet
		starter?: import('./starter/starterPrompts.svelte').ChatStarter
		onSent?: () => void
		inputPreface?: import('svelte').Snippet
		actingOn?: import('svelte').Snippet
		workModeLock?: import('./workMode').WorkModeLock
		// Seed / observe the composer's draft (forwarded to AIChatDisplay).
		initialInstructions?: string
		onDraftChange?: (text: string) => void
		initialAttachments?: import('./messageDraft.svelte').DraftAttachments
		onAttachmentsChange?: (attachments: import('./messageDraft.svelte').DraftAttachments) => void
		/** Composer placeholder for the first message. Falls back to the per-AI-mode wording. */
		placeholder?: string
	} = $props()

	const isAdmin = $derived($userStore?.is_admin || $userStore?.is_super_admin)
	// The session's own workspace's config, never the tab's. Undefined while it loads (disabled,
	// with no message: nothing is known to be wrong yet) and after its load failed.
	const aiInfo = $derived(aiChatManager.aiInfo)
	const hasCopilot = $derived(aiInfo?.enabled === true)
	// Another tab is running a turn on this session: transcript stays readable,
	// composer locks, and the chat re-reads the shared record when the turn ends.
	const runHeldElsewhere = $derived(aiChatManager.runHeldElsewhere)
	const disabled = $derived(
		forceDisabled ||
			runHeldElsewhere ||
			!hasCopilot ||
			(aiChatManager.mode === AIMode.SCRIPT &&
				aiChatManager.scriptEditorOptions?.lang &&
				!SUPPORTED_CHAT_SCRIPT_LANGUAGES.includes(aiChatManager.scriptEditorOptions.lang))
	)
	// A spent free grant is not an unconfigured workspace: AIChatDisplay already shows an
	// in-thread banner naming the real cause and linking to the key settings, so the generic
	// "enable Windmill AI" line would both duplicate it and misstate why the chat is off.
	const freeTierExhausted = $derived(aiInfo?.freeTier?.exhausted === true)
	const disabledMessage = $derived(
		forceDisabled
			? forceDisabledMessage
			: runHeldElsewhere
				? // The typing indicator and the composer placeholder already carry
					// this state; a footer note would say it a third time.
					''
				: freeTierExhausted || !aiInfo
					? !aiInfo && aiChatManager.aiInfoFailed
						? "Couldn't load this workspace's AI settings. Reload the page to try again."
						: ''
					: !hasCopilot
						? aiInfo.workspaceDisabled
							? 'Windmill AI is hidden in this workspace'
							: $aiUserDisabled
								? 'Windmill AI is disabled in your account settings'
								: isAdmin
									? 'Enable Windmill AI in your [workspace settings](/workspace_settings?tab=ai) to use this chat, or hide AI sessions there'
									: 'Ask an admin to enable Windmill AI in this workspace to use this chat'
						: aiChatManager.mode === AIMode.SCRIPT &&
							  aiChatManager.scriptEditorOptions?.lang &&
							  !SUPPORTED_CHAT_SCRIPT_LANGUAGES.includes(aiChatManager.scriptEditorOptions.lang)
							? `Windmill AI does not support the ${aiChatManager.scriptEditorOptions.lang} language yet.`
							: ''
	)

	const suggestions = [
		'Where can I see my latest runs?',
		'How do I trigger a script with a webhook endpoint?',
		'How can I connect to a database?',
		'How do I schedule a recurring job?'
	]

	export async function sendRequest(
		options: {
			removeDiff?: boolean
			addBackCode?: boolean
			instructions?: string
			mode?: AIMode
			lang?: ScriptLang | 'bunnative'
			isPreprocessor?: boolean
		} = {}
	) {
		aiChatManager.sendRequest(options)
	}

	export function focusInput(selection?: ComposerSelection) {
		aiChatDisplay?.focusInput(selection)
	}

	export function flashComposer() {
		aiChatDisplay?.flashComposer()
	}

	export function scrollToMessage(
		matches: (message: import('./shared').DisplayMessage) => boolean
	): boolean {
		return aiChatDisplay?.scrollToMessage(matches) ?? false
	}

	export function openAssistantSettings(
		section: import('./AssistantSettingsModal.svelte').AssistantSettingsSection,
		root?: string
	) {
		aiChatDisplay?.openAssistantSettings(section, root)
	}

	export function prefill(text: string) {
		aiChatDisplay?.prefill(text)
	}

	export async function attachContext(element: import('./context').ContextElement) {
		await aiChatDisplay?.attachContext(element)
	}

	const historyManager = aiChatManager.historyManager

	let aiChatDisplay: AIChatDisplay | undefined = $state(undefined)

	$effect(() => {
		aiChatManager.listenForDbSchemasChanges($dbSchemas)
	})

	$effect(() => {
		aiChatManager.listenForContextChange($dbSchemas, $workspaceStore)
	})

	$effect(() => {
		aiChatManager.updateMode(untrack(() => aiChatManager.mode))
	})

	// A chat kept mounted while hidden (the sessions page's, on every other page) must leave
	// the browser its Cmd+L.
	const hostActive = overlayHostActive()
</script>

<svelte:window
	onkeydown={(e) => {
		if (!hostActive()) return
		if ((e.ctrlKey || e.metaKey) && e.key === 'l') {
			e.preventDefault()
			aiChatDisplay?.focusInput()
		}
	}}
/>

<AIChatDisplay
	bind:this={aiChatDisplay}
	pastChats={historyManager.getPastChats()}
	bind:selectedContext={
		() => aiChatManager.contextManager.getSelectedContext(),
		(sc) => aiChatManager.contextManager.setSelectedContext(sc)
	}
	availableContext={aiChatManager.mode === AIMode.APP
		? aiChatManager.getAppAvailableContext()
		: aiChatManager.contextManager.getAvailableContext()}
	messages={aiChatManager.currentReply || aiChatManager.currentReasoning
		? [
				...aiChatManager.displayMessages,
				{
					role: 'assistant',
					content: aiChatManager.currentReply,
					...(aiChatManager.currentReasoning
						? {
								reasoning: aiChatManager.currentReasoning,
								reasoningDurationMs: aiChatManager.currentReasoningDurationMs
							}
						: {}),
					streaming: true,
					contextElements: aiChatManager.contextManager
						.getSelectedContext()
						.filter((c) => c.type === 'code')
				}
			]
		: aiChatManager.displayMessages}
	saveAndClear={aiChatManager.saveAndClear}
	deletePastChat={(id) => {
		historyManager.deletePastChat(id)
	}}
	loadPastChat={(id) => {
		aiChatManager.loadPastChat(id)
	}}
	askAi={aiChatManager.askAi}
	hasDiff={aiChatManager.scriptEditorOptions &&
		!!aiChatManager.scriptEditorOptions.lastDeployedCode &&
		aiChatManager.scriptEditorOptions.lastDeployedCode !==
			aiChatManager.scriptEditorOptions.getCode()}
	diffMode={aiChatManager.scriptEditorOptions?.diffMode ?? false}
	{disabled}
	{disabledMessage}
	{suggestions}
	{hideHeader}
	{hideModeSelector}
	{wideLayout}
	{stickyUserMessage}
	{emptyHint}
	{starter}
	{onSent}
	{inputPreface}
	{actingOn}
	{workModeLock}
	{initialInstructions}
	{onDraftChange}
	{initialAttachments}
	{onAttachmentsChange}
	{placeholder}
></AIChatDisplay>
