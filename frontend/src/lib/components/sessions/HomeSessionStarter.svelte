<script lang="ts">
	import { onMount, setContext } from 'svelte'
	import AIChat from '$lib/components/copilot/chat/AIChat.svelte'
	import type { AIChatManager } from '$lib/components/copilot/chat/AIChatManager.svelte'
	import type { StarterPrompts } from '$lib/components/copilot/chat/starter/starterPrompts.svelte'
	import { goto } from '$lib/navigation'
	import { getOrCreateRuntime } from './sessionRuntime.svelte'
	import {
		getSessionDraftAttachments,
		getSessionDraftPrompt,
		setSessionDraftAttachments,
		selectSession,
		sessionPageHref,
		sessionState,
		setSessionDraftPrompt,
		setSessionDirectIn
	} from './sessionState.svelte'
	import { useWorkModeLock } from './workModeLock.svelte'
	import { AIWorkMode } from '$lib/components/copilot/chat/workMode'
	import type { HomeChat } from './homeComposerContext.svelte'
	import WorkInForkToggle from './WorkInForkToggle.svelte'
	import ProtectedBuildDialog from './ProtectedBuildDialog.svelte'
	import { useForkStaging } from './forkStaging.svelte'
	import { resource } from 'runed'
	import { canWorkDirectly } from '$lib/components/copilot/chat/global/sessionAccess'

	// Home's block is the unsent session's own chat, run by that session's manager: the
	// composer, its controls and what a send does are the session's, not a copy of them.
	// HomeComposer mounts it, for one session, once its config and the item count are known.
	let {
		sessionId,
		starterPrompts,
		opened,
		onReady
	}: {
		sessionId: string
		starterPrompts: StarterPrompts
		/** Whether the user had the composer open when the chat took over. */
		opened: boolean
		onReady: (chat: HomeChat) => void
	} = $props()

	const runtime = getOrCreateRuntime(sessionState.sessions.find((s) => s.id === sessionId)!)
	setContext<AIChatManager>('aiChatManager', runtime.manager)

	const session = $derived(sessionState.sessions.find((s) => s.id === sessionId))
	// The draft acts on the workspace the page header names: holdHomeDraft keeps it there, so
	// the lock's way out to a dev workspace switches the page.
	const forkStaging = useForkStaging(() => session)
	// On a protected workspace, picking a mode that builds asks where to build.
	let protectedPick: { mode: AIWorkMode; workspace: string } | undefined = $state(undefined)
	let protectedDialogOpen = $state(false)
	const directAllowed = resource(
		() => forkStaging.workspace,
		async (ws) => (ws ? canWorkDirectly(ws) : false)
	)
	const workModeLock = useWorkModeLock(
		() => session,
		true,
		() =>
			forkStaging.available || directAllowed.current
				? (mode) => {
						const ws = forkStaging.workspace
						if (!ws) return
						protectedPick = { mode, workspace: ws }
						protectedDialogOpen = true
					}
				: undefined
	)
	async function workInFork() {
		const pick = protectedPick
		if (pick && (await forkStaging.stage())) runtime.manager.setWorkMode(pick.mode)
	}
	function workDirectly() {
		const pick = protectedPick
		if (!pick) return
		setSessionDirectIn(sessionId, pick.workspace)
		void runtime.manager.refreshSessionAccess(pick.workspace)
		runtime.manager.setWorkMode(pick.mode)
	}
	function leaveDirect() {
		const ws = session?.direct_in
		setSessionDirectIn(sessionId, undefined)
		if (ws) void runtime.manager.refreshSessionAccess(ws)
	}
	// The turn is already running on the session's manager; the page it belongs to takes over.
	function onSent() {
		selectSession(sessionId)
		void goto(sessionPageHref(sessionId))
	}

	let aiChat: AIChat | undefined = $state(undefined)
	// What the tree's folder badges count. The send path loads these, and Home has not sent.
	let scopeLoaded = $state(false)
	onMount(() => {
		onReady({
			attach: async (element) => {
				await aiChat?.attachContext(element)
			},
			attachFiles: async (files) => {
				await aiChat?.attachFiles(files)
			},
			focus: (selection) => aiChat?.focusInput(selection),
			flash: () => aiChat?.flashComposer(),
			prefill: (text) => aiChat?.prefill(text),
			openSettings: (section, root) => aiChat?.openAssistantSettings(section, root),
			get scopeResources() {
				return scopeLoaded ? runtime.manager.scopeResources : undefined
			}
		})
		const manager = runtime.manager
		if (manager.loading || manager.sendInFlight) {
			scopeLoaded = true
			return
		}
		void Promise.all([
			manager.refreshGlobalIdentity(),
			manager.refreshGlobalFolderInstructions(),
			manager.refreshGlobalSkills(),
			manager.refreshMcpServers()
		]).finally(() => (scopeLoaded = true))
	})
</script>

{#snippet actingOn()}
	{#if session}
		<WorkInForkToggle {session} staging={forkStaging} onLeaveDirect={leaveDirect} />
	{/if}
{/snippet}

{#if protectedPick}
	<ProtectedBuildDialog
		bind:isOpen={protectedDialogOpen}
		workspace={protectedPick.workspace}
		canFork={forkStaging.available}
		canDirect={!!directAllowed.current}
		onFork={() => void workInFork()}
		onDirect={workDirectly}
	/>
{/if}

{#if session}
	<AIChat
		bind:this={aiChat}
		hideHeader
		wideLayout
		initialInstructions={getSessionDraftPrompt(sessionId)}
		onDraftChange={(text) => setSessionDraftPrompt(sessionId, text)}
		initialAttachments={getSessionDraftAttachments(sessionId)}
		onAttachmentsChange={(a) => setSessionDraftAttachments(sessionId, a)}
		starter={{
			suggestions: starterPrompts.suggestions,
			restsOpen: starterPrompts.empty ?? false,
			opened
		}}
		{onSent}
		{actingOn}
		workModeLock={workModeLock.current}
	/>
{/if}
