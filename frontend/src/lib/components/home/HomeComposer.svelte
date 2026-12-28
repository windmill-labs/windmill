<!--
@component
Home's composer. At rest it is a light field drawn as the chat's own one-line composer; the chat,
over a megabyte of code, takes its place once the user is about to use it. What was typed meanwhile
is the session's draft, which the chat starts from.
-->
<script lang="ts" module>
	import type HomeSessionStarterComponent from '../sessions/HomeSessionStarter.svelte'

	// Kept once loaded, so a return to Home renders the chat in its first frame.
	let loadedStarter: typeof HomeSessionStarterComponent | undefined
	function loadStarter() {
		return import('../sessions/HomeSessionStarter.svelte').then((m) => (loadedStarter = m.default))
	}

	// Crossing the composer on the way to the lists below is not reaching for it.
	const HOVER_INTENT_MS = 100
</script>

<script lang="ts">
	import { onMount, tick, type Snippet } from 'svelte'
	import { ArrowUp, MessagesSquare } from 'lucide-svelte'
	import { goto } from '$lib/navigation'
	import {
		copilotSessionModel,
		getWorkspaceCopilotInfo,
		tryResolveModelFor,
		workspaceCopilotInfoFailed
	} from '$lib/aiStore'
	import { aiUserDisabled, userStore, workspaceStore } from '$lib/stores'
	import Button from '../common/button/Button.svelte'
	import ChatModelSettings from '../copilot/ChatModelSettings.svelte'
	import ComposerPlaceholder from '../copilot/chat/ComposerPlaceholder.svelte'
	import { aiUnavailableMessage } from '../copilot/chat/aiUnavailable'
	import {
		composerBoxClass,
		READ_STARTER_PLACEHOLDER,
		STARTER_PLACEHOLDER,
		USE_STARTER_PLACEHOLDER,
		type ComposerSelection
	} from '../copilot/chat/composerBox'
	import { sessionModelButton } from '../copilot/chat/sessionModelButton'
	import { StarterPrompts } from '../copilot/chat/starter/starterPrompts.svelte'
	import { AIWorkMode } from '../copilot/chat/workMode'
	import { homeComposerContext } from '../sessions/homeComposerContext.svelte'
	import type { HomeChat } from '../sessions/homeComposerContext.svelte'
	import {
		getEffectiveWorkspaceId,
		getSessionDraftAttachments,
		getSessionDraftPrompt,
		holdHomeDraft,
		homeDraft,
		homeStarterSession,
		selectSession,
		sessionPageHref,
		sessionState,
		setSessionAutoSend,
		setSessionDraftPrompt,
		takeHomeDraftFlash,
		takeHomeDraftFocus
	} from '../sessions/sessionState.svelte'
	import { useWorkModeLock } from '../sessions/workModeLock.svelte'
	import { useScopeResources } from './scopeResources.svelte'

	let {
		restsOpen,
		skeleton,
		onSettled
	}: {
		/** Whether the composer rested open here last time, which draws `skeleton` until known. */
		restsOpen: boolean
		skeleton: Snippet
		/** Reports the height the composer first took, for the next skeleton to take. */
		onSettled: (height: number) => void
	} = $props()

	// Picked once; the parent remounts this on a workspace family switch and whenever another
	// draft is asked for (New session, a draft picked in the session list).
	const sessionId = homeStarterSession().id
	holdHomeDraft(sessionId)
	const session = $derived(sessionState.sessions.find((s) => s.id === sessionId))
	const workspace = $derived(session && getEffectiveWorkspaceId(session))

	const info = $derived(workspace ? getWorkspaceCopilotInfo(workspace) : undefined)
	const infoFailed = $derived(!!workspace && workspaceCopilotInfoFailed(workspace))
	const lock = useWorkModeLock(() => session, true)
	const heldInUse = $derived(!!lock.current || session?.workMode === AIWorkMode.USE)
	const starterPrompts = new StarterPrompts(
		() => $workspaceStore ?? undefined,
		() => !heldInUse
	)
	// Latched, so a workspace switch or a save's reload does not unmount the chat meanwhile.
	let knownOnce = false
	const known = $derived(
		(knownOnce ||= (!!info || infoFailed) && starterPrompts.empty !== undefined)
	)
	const usable = $derived(info?.enabled === true)

	// Typed or attached earlier, or a scope whose chip the resting field does not draw.
	const attachments = getSessionDraftAttachments(sessionId)
	const seeded =
		!!getSessionDraftPrompt(sessionId)?.trim() ||
		(!!attachments && Object.values(attachments).some((lane) => lane.length > 0)) ||
		!!homeStarterSession().workingIn
	let asked = $state(!!loadedStarter || seeded || homeDraft.focus || homeDraft.flash)
	const chatNeeded = $derived(
		asked || (usable && starterPrompts.empty === true) || info?.freeTier?.exhausted === true
	)
	let Starter = $state.raw(loadedStarter)
	$effect(() => {
		// Left uncaught: the root layout answers a failed chunk with a toast that offers a reload.
		if (chatNeeded && !Starter) void loadStarter().then((c) => (Starter = c))
	})

	let text = $state('')
	let selection: ComposerSelection | undefined = $state()
	let composing = $state(false)
	// Between a press and its release the browser is still placing the caret in the field.
	let pressing = $state(false)
	let sending = $state(false)
	let field: ComposerPlaceholder | undefined = $state()
	let showChat = $state(false)
	$effect.pre(() => {
		if (chatNeeded && Starter && known && !composing && !pressing && !sending) showChat = true
	})

	let chat: HomeChat | undefined = $state.raw()
	let resolveChat: (ready: HomeChat) => void
	const chatReady = new Promise<HomeChat>((resolve) => (resolveChat = resolve))
	function useChat(): Promise<HomeChat> {
		asked = true
		return chatReady
	}
	function onChatReady(ready: HomeChat) {
		chat = ready
		// In the frame that replaced the field, so no key pressed in between is lost.
		if (takeHomeDraftFocus() || selection) ready.focus(selection)
		if (takeHomeDraftFlash()) ready.flash()
		resolveChat(ready)
	}

	function onType(value: string) {
		text = value
		asked = true
		setSessionDraftPrompt(sessionId, value)
	}
	// The session page loads the chat and sends the draft on arrival, so this waits on neither.
	function send() {
		sending = true
		setSessionDraftPrompt(sessionId, text)
		setSessionAutoSend(sessionId)
		selectSession(sessionId)
		void goto(sessionPageHref(sessionId))
	}

	let hoverTimer: ReturnType<typeof setTimeout> | undefined
	function onHover() {
		if (!usable || asked) return
		clearTimeout(hoverTimer)
		hoverTimer = setTimeout(() => (asked = true), HOVER_INTENT_MS)
	}

	async function focusComposer() {
		if (chat) return chat.focus()
		homeDraft.focus = true
		asked = true
		await tick()
		field?.focus()
	}

	const scopeResources = useScopeResources(() => workspace)
	onMount(() => {
		const unregister = homeComposerContext.register({
			sessionId,
			attach: async (element) => (await useChat()).attach(element),
			focus: () => void focusComposer(),
			flash: async () => (await useChat()).flash(),
			prefill: async (value) => (await useChat()).prefill(value),
			openSettings: async (section, root) => (await useChat()).openSettings(section, root),
			get scopeResources() {
				return chat?.scopeResources ?? scopeResources.current
			}
		})
		return () => {
			clearTimeout(hoverTimer)
			unregister()
		}
	})

	const model = $derived(
		info && tryResolveModelFor(info, session?.model ?? $copilotSessionModel ?? undefined)
	)
	const unavailable = $derived(
		aiUnavailableMessage(info, {
			failed: infoFailed,
			userDisabled: $aiUserDisabled,
			isAdmin: !!($userStore?.is_admin || $userStore?.is_super_admin)
		})
	)
	const placeholder = $derived(
		lock.current?.readsOnly
			? READ_STARTER_PLACEHOLDER
			: heldInUse
				? USE_STARTER_PLACEHOLDER
				: STARTER_PLACEHOLDER
	)
	const shape = $derived(
		showChat
			? 'chat'
			: known && !usable && !asked
				? 'unavailable'
				: !selection && (seeded || (known ? starterPrompts.empty : restsOpen))
					? 'skeleton'
					: 'field'
	)

	// A seeded draft holds the composer open, which is not the shape it rests in once the draft
	// is sent, and neither is a focused one.
	let block: HTMLDivElement | undefined = $state()
	let settled = seeded || homeDraft.focus
	$effect(() => {
		if (settled || !block || !known || (shape === 'chat' ? !chat : shape === 'skeleton')) return
		settled = true
		if (selection) return
		const measured = block
		requestAnimationFrame(() => measured.isConnected && onSettled(measured.offsetHeight))
	})
</script>

<svelte:window
	onpointerup={() => (pressing = false)}
	onpointercancel={() => (pressing = false)}
	onkeydown={(e) => {
		// AIChat's own shortcut, once it is there.
		if (shape === 'field' && (e.ctrlKey || e.metaKey) && e.key === 'l') {
			e.preventDefault()
			void focusComposer()
		}
	}}
/>

{#if session}
	{#if showChat && Starter}
		<div bind:this={block}>
			<Starter {sessionId} {starterPrompts} onReady={onChatReady} />
		</div>
	{:else if shape === 'skeleton'}
		{@render skeleton()}
	{:else if shape === 'unavailable'}
		<div bind:this={block} class="flex flex-col pb-2">
			<div class="mt-1 {composerBoxClass(true)}">
				<div class="flex items-start">
					<span class="flex items-center h-5 mt-[13px] ml-4 shrink-0">
						<MessagesSquare size={16} class="text-ai" />
					</span>
					<span class="mt-px ml-px pl-2 pr-4 pt-3 pb-1 text-xs leading-5 text-disabled">
						{placeholder}
					</span>
				</div>
				<div class="flex flex-row items-center justify-end gap-1.5 px-3 pb-1.5">
					<div class="text-primary text-xs my-2 px-2">{@render message(unavailable)}</div>
					<Button
						variant="subtle"
						unifiedSize="sm"
						iconOnly
						title="Send"
						startIcon={{ icon: ArrowUp }}
						disabled
					/>
				</div>
			</div>
		</div>
	{:else}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<!-- `data-composer-open`: while the reader is in Home's composer, Home keeps it at the top
		     and quiets its cards. -->
		<div
			bind:this={block}
			data-session-composer
			data-composer-open={selection ? '' : undefined}
			class="flex flex-col pb-2"
			onpointerenter={onHover}
			onpointerleave={() => clearTimeout(hoverTimer)}
			onpointerdown={() => (pressing = true)}
			onclick={() => field?.focus()}
			onkeydown={(e) => {
				if (e.key === 'Escape' && !e.isComposing && !text.trim()) {
					;(document.activeElement as HTMLElement | null)?.blur()
				}
			}}
		>
			<ComposerPlaceholder
				bind:this={field}
				bind:value={() => text, onType}
				{placeholder}
				autofocus={homeDraft.focus}
				onSelectionChange={(s) => {
					selection = s
					if (s) asked = true
				}}
				onCompositionChange={(c) => (composing = c)}
				onSend={send}
			>
				{#snippet oneLine()}
					<!-- A picture of the button until the chat brings its menu: a click on it opens the
					     composer, which holds the real one. -->
					<div inert>
						{#if model}
							<ChatModelSettings config={sessionModelButton(model, info, () => {})} />
						{/if}
					</div>
				{/snippet}
			</ComposerPlaceholder>
		</div>
	{/if}
{/if}

{#snippet message(md: string)}
	{@const link = /^(.*)\[(.+)\]\((.+)\)(.*)$/.exec(md)}
	{#if link}
		{link[1]}<a href={link[3]}>{link[2]}</a>{link[4]}
	{:else}
		{md}
	{/if}
{/snippet}
