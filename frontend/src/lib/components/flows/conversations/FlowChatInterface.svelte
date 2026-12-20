<script lang="ts">
	import { Button } from '$lib/components/common'
	import { Loader2, MessageCircle, Settings2 } from 'lucide-svelte'
	import AIChatDisplay from '$lib/components/copilot/chat/AIChatDisplay.svelte'
	import { setChatViewHost } from '$lib/components/copilot/chat/chatViewHost'
	import type { FlowChatViewHost } from './flowChatViewHost.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import GfmMarkdown from '$lib/components/GfmMarkdown.svelte'
	import { emptyString, DynamicInput } from '$lib/utils'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { tick, untrack } from 'svelte'
	import type { Chat } from 'windmill-chat'
	import { saveFlowChatInputs } from './flowChatProps'
	import { JobService, ResourceService, type FlowModule } from '$lib/gen'
	import { resource } from 'runed'
	import { useWorkspaceStorageConfigured } from '$lib/components/inputTransformEnv.svelte'
	import {
		attachmentsTargetFor,
		PER_TURN_AGENT_CHAT_INPUT_KEY,
		resolveAgentChatInputs
	} from './agentAttachmentInput'
	import { deepEqual } from 'fast-equals'
	import FlowChatModelSettings from './FlowChatModelSettings.svelte'
	import FlowChatMcpSettings from './FlowChatMcpSettings.svelte'
	import { mcpInputLabel, mcpInputProvider, mcpSchemaInputs } from '../mcpPassedInputs'
	import { pendingAgentApproval, type PendingAgentRequest } from '$lib/components/agentRequest'
	import {
		agentModelGap,
		chatLinkedAgentPaths,
		composerOwnedInputs,
		resolveAgentModelWiring,
		showsModelButton,
		withoutRejectedEffort,
		type SavedAgentProviders
	} from './agentChatInputs'

	interface Props {
		chat: Chat
		/** The conversation's host, which outlives this panel. One panel follows one chat for
		 * its whole life, so a later value of either prop never reaches it. */
		chatHost: FlowChatViewHost
		/** The flow inputs the reader chose, shared by every conversation in the flow: FlowChat
		 * holds them, since each conversation has a panel of its own mounted. */
		inputValues: Record<string, any>
		/** Whether a conversation is a test chat, once the list has said. */
		isTestOf?: (conversationId: string) => boolean | undefined
		deploymentInProgress?: boolean
		additionalInputsSchema?: Record<string, any>
		/** The flow's modules, read for the AI agent inputs the composer drives: the provider wiring
		 * and the attachments input. */
		flowModules?: FlowModule[]
		path: string
		/** What the stored inputs are filed under when the path is not steady (see FlowChat). */
		identity?: string
		workspace?: string
		/** The flow's description, shown under the empty transcript's prompt. */
		description?: string
		wideLayout?: boolean
		/** What this surface's runs create: previews in the editor, deployed runs on the flow page. */
		conversationKind?: 'test' | 'deployed'
		/** What a message runs, as the composer names it. */
		subject?: 'flow' | 'agent'
		/** The host's own controls, after the model's in the composer's footer. */
		extraSettings?: import('svelte').Snippet
	}

	let {
		chat,
		chatHost: chatHostProp,
		inputValues = $bindable(),
		isTestOf = undefined,
		deploymentInProgress = false,
		additionalInputsSchema,
		flowModules,
		path,
		identity = undefined,
		workspace = undefined,
		description = undefined,
		wideLayout = false,
		conversationKind = 'deployed',
		subject = 'flow',
		extraSettings = undefined
	}: Props = $props()

	const roleCaps = useRoleCapabilities()
	// Derive helperScript for dynamic inputs from schema
	const dynamicInputHelperScript = $derived(
		DynamicInput.flowHelperScript(
			additionalInputsSchema?.['x-windmill-dyn-select-code'],
			additionalInputsSchema?.['x-windmill-dyn-select-lang'],
			path,
			!$roleCaps.code || conversationKind === 'deployed'
		)
	)

	// The composer's attachments feed this input, and the paperclip is its whole editor.
	const attachmentsTarget = $derived.by(() => {
		const target = attachmentsTargetFor(
			resolveAgentChatInputs(flowModules, additionalInputsSchema).find(
				(input) => input.key === PER_TURN_AGENT_CHAT_INPUT_KEY
			)
		)
		const required: unknown = additionalInputsSchema?.required
		return target && Array.isArray(required) && required.includes(target.name)
			? { ...target, required: true }
			: target
	})
	// Uploading needs the workspace's object storage; without one the `+` is drawn disabled
	// saying so, since the modal could not upload either.
	const workspaceStorage = useWorkspaceStorageConfigured(() => workspace)

	// The model gets its own button, shaped like the copilot's model settings, driven by
	// whichever provider fields the flow exposes. Attachments are the paperclip's; every other
	// flow input is asked for in the Configure-inputs modal.
	// A step linked to a saved agent takes its provider from the agent, so that is read here. One
	// the reader cannot load leaves the wiring unreadable, and the model button away.
	const savedProviders = resource(
		() => ({ workspace, paths: chatLinkedAgentPaths(flowModules) }),
		async ({ workspace, paths }): Promise<SavedAgentProviders> => {
			if (!workspace || paths.length === 0) return {}
			const entries = await Promise.all(
				paths.map(async (path) => {
					try {
						const value: any = await ResourceService.getResourceValue({ workspace, path })
						return [path, value?.provider] as const
					} catch {
						return [path, undefined] as const
					}
				})
			)
			return Object.fromEntries(entries)
		}
	)
	const modelWiring = $derived(resolveAgentModelWiring(flowModules, savedProviders.current))
	// An agent with nothing to call cannot answer, and the composer cannot fix it, so the
	// chat says what to go and do instead of offering controls that write nowhere.
	const modelGap = $derived(agentModelGap(modelWiring, subject))
	const showModelButton = $derived(showsModelButton(modelWiring))

	const inFlowTest = $derived(conversationKind === 'test' && subject === 'flow')
	const mcpInputs = $derived(mcpSchemaInputs(additionalInputsSchema))
	const mcpLabels = $derived(
		Object.fromEntries(mcpInputs.map((name) => [name, mcpInputLabel(flowModules, name)]))
	)
	const mcpProviders = $derived(
		Object.fromEntries(mcpInputs.map((name) => [name, mcpInputProvider(flowModules, name)]))
	)
	const mcpMissing = $derived(
		mcpInputs.some(
			(name) => !effectiveInputs[name] && additionalInputsSchema?.required?.includes(name)
		)
	)

	let showInputsModal = $state(false)
	let modalDraft = $state<Record<string, any>>({})

	/** What the flow's own form would open on. */
	function schemaDefaults(schema: Record<string, any> | undefined): Record<string, any> {
		const properties: Record<string, any> = schema?.properties ?? {}
		return Object.fromEntries(
			Object.entries(properties)
				.filter(([, property]) => property?.default !== undefined)
				.map(([name, property]) => [name, property.default])
		)
	}

	// Derived rather than seeded into `inputValues`: the schema arrives with the flow, which
	// on the deployed page is after this mounts, and only what the reader actually chose
	// belongs in storage. A stored value wins over the default, including a deliberate empty.
	// Except an MCP input's: the run acts through that server with the reader's credentials, so
	// only a server the reader picked counts, never one the flow's author set as its default.
	const effectiveInputs = $derived({
		...Object.fromEntries(
			Object.entries(schemaDefaults(additionalInputsSchema)).filter(
				([name]) => !mcpInputs.includes(name)
			)
		),
		...inputValues
	})
	let mcpConsentPending = $state(false)

	// What the run actually gets. The composer's own controls keep themselves consistent as
	// they are used; this is where a pair that was never chosen through them — a stored
	// value, an author's default — is made safe before it reaches the provider.
	const runInputs = $derived(withoutRejectedEffort(modelWiring, effectiveInputs))

	function setInputValue(name: string, value: any) {
		inputValues = { ...inputValues, [name]: value }
		saveFlowChatInputs({ path, identity }, inputValues)
	}

	function handleModalConfirm() {
		// The modal opens on `effectiveInputs`, so its draft carries a value for every
		// defaulted input whether or not the reader touched one. Storing those would pin
		// today's defaults for good — `effectiveInputs` gives a stored value precedence, so
		// a later change to the flow's schema would never reach this reader again.
		const defaults = schemaDefaults(additionalInputsSchema)
		const kept = Object.fromEntries(
			Object.entries({ ...inputValues, ...modalDraft }).filter(
				([name, value]) => !deepEqual(value, defaults[name])
			)
		)
		inputValues = kept
		saveFlowChatInputs({ path, identity }, inputValues)
		showInputsModal = false
	}

	function openInputsModal() {
		modalDraft = { ...effectiveInputs, ...inputValues }
		showInputsModal = true
	}

	// The host belongs to the conversation, not to this panel: the pool keeps it alive so a
	// message queued here still goes out once the reader has moved on. What it reads is this
	// panel's, set on mount; one panel shows one conversation for its whole life.
	const chatHost = untrack(() => chatHostProp)
	chatHost.setOptions({
		additionalInputs: () => (additionalInputsSchema ? { ...runInputs } : undefined),
		attachmentsTarget: () => attachmentsTarget,
		attachmentsUnavailable: () =>
			workspaceStorage.current
				? undefined
				: 'This workspace has no object storage, so files cannot be attached.',
		workspace: () => workspace,
		sendDisabled: () => !!disabledMessage || mcpMissing || mcpConsentPending,
		// The model controls only: a retry changes model when the reader did, but replays
		// the run's own attachments rather than whatever the composer holds now.
		inputsShownInComposer: () => [...composerOwnedInputs(modelWiring, undefined), ...mcpInputs],
		agentRequest: () => agentRequest
	})
	setChatViewHost(chatHost)

	// Read off the host's own conversation: a message queued here goes out after the reader
	// has moved on, when the shown conversation may be of the other kind.
	const isTest = $derived.by(() => {
		const id = chatHost.state.conversationId
		return id === undefined ? undefined : isTestOf?.(id)
	})
	// A chat of the other kind can be read from here but not added to: the server refuses a
	// preview run into a deployed conversation and the reverse, so the composer says why first.
	const wrongKindReason = $derived.by(() => {
		if (isTest === undefined || isTest === (conversationKind === 'test')) return undefined
		return isTest
			? 'This chat was run from the flow editor. Start a new chat to continue here.'
			: 'This chat belongs to the deployed flow. Start a new chat to test.'
	})
	const disabledMessage = $derived.by(() => {
		if (!$roleCaps.run) return `Your role cannot run ${subject}s in this workspace.`
		if (deploymentInProgress) return 'Deployment in progress'
		return modelGap ?? wrongKindReason ?? ''
	})

	let display: AIChatDisplay | undefined
	export function focusInput() {
		if (!disabledMessage && !showInputsModal) display?.focusInput()
	}

	// What the Configure-inputs modal asks for: every flow input the composer does not
	// edit itself.
	const modalSchema = $derived.by(() => {
		if (!additionalInputsSchema) return undefined
		const promoted = new Set([...composerOwnedInputs(modelWiring, attachmentsTarget), ...mcpInputs])
		const properties = Object.fromEntries(
			Object.entries(additionalInputsSchema.properties ?? {}).filter(([key]) => !promoted.has(key))
		)
		if (Object.keys(properties).length === 0) return undefined
		const required: string[] = Array.isArray(additionalInputsSchema.required)
			? additionalInputsSchema.required
			: []
		return {
			...additionalInputsSchema,
			properties,
			required: required.filter((key) => !promoted.has(key))
		}
	})

	const modalMissingRequired = $derived.by(() => {
		if (!modalSchema?.required?.length) return false
		return modalSchema.required.some((field: string) => {
			const value = effectiveInputs[field]
			return value === undefined || value === '' || value === null
		})
	})

	// Only a flow that can ask a person something reads its running turn's status. Read off the
	// flow, not the stream: an agent that does not stream sends no tool call. A linked agent's
	// tools are not loaded here, so it counts; only a top-level step's request is answered from
	// the chat.
	const mayRequestApproval = $derived(
		(flowModules ?? []).some((module) => {
			const value = module.value as any
			return (
				value?.type === 'aiagent' &&
				(!!value.agent ||
					value.tools?.some(
						(tool: any) => tool?.requires_approval || tool?.value?.tool_type === 'question'
					))
			)
		})
	)
	const approvalJobId = $derived(mayRequestApproval ? chatHost.state.runningJobId : undefined)

	// The stream only says a call is running; the request to answer, and the job that answers
	// it, are on the flow's status.
	let agentRequest = $state<PendingAgentRequest | undefined>(undefined)
	$effect(() => {
		const id = approvalJobId
		agentRequest = undefined
		if (!id || !workspace) return
		const args = { workspace, id, noLogs: true }
		let stopped = false
		const load = async () => {
			try {
				const job = await JobService.getJob(args)
				if (!stopped) agentRequest = pendingAgentApproval(job)
			} catch {
				// transient; the next poll reads it again
			}
		}
		void load()
		const interval = setInterval(load, 2000)
		return () => {
			stopped = true
			clearInterval(interval)
		}
	})

	// Older pages load when the reader reaches the top; the viewport stays where it was.
	let scrollElement = $state<HTMLDivElement | undefined>(undefined)
	let loadingOlder = false
	async function handleTranscriptScroll() {
		const state = chatHost.state
		if (!scrollElement || !state.hasMoreMessages || state.loadingMessages || loadingOlder) return
		if (scrollElement.scrollTop > 10) return
		loadingOlder = true
		const previousHeight = scrollElement.scrollHeight
		try {
			await chat.loadOlderMessages()
			await tick()
			scrollElement.scrollTop = scrollElement.scrollHeight - previousHeight
		} finally {
			loadingOlder = false
		}
	}
</script>

{#if modalSchema}
	<Modal
		title={inFlowTest ? 'Chat input values' : 'Configure inputs'}
		description={inFlowTest
			? 'These values are saved in this browser and sent with each message.'
			: undefined}
		manageFocus={inFlowTest}
		enterConfirms={!inFlowTest}
		bind:open={showInputsModal}
	>
		<SchemaForm
			schema={modalSchema}
			bind:args={modalDraft}
			helperScript={dynamicInputHelperScript}
			{workspace}
		/>
		{#snippet actions()}
			<Button onClick={handleModalConfirm} variant="accent">Save</Button>
		{/snippet}
	</Modal>
{/if}

{#snippet emptyHint()}
	<div class="flex-1 text-center text-tertiary flex items-center justify-center flex-col">
		{#if chatHost.state.loadingMessages}
			<Loader2 size={32} class="animate-spin" />
		{:else}
			<MessageCircle size={48} class="mx-auto mb-4 opacity-50" />
			<p class="text-lg font-medium">
				{$roleCaps.run ? 'Start a conversation' : 'No messages yet'}
			</p>
			{#if $roleCaps.run}
				<p class="text-sm">Send a message to run the {subject} and see the results</p>
			{/if}
			{#if !emptyString(description)}
				<div class="mt-6 pt-4 border-t max-w-md text-left text-xs text-tertiary">
					<GfmMarkdown md={description ?? ''} noPadding prose="sm" />
				</div>
			{/if}
		{/if}
	</div>
{/snippet}

{#snippet footerSettings()}
	{#if modalSchema}
		<div class="relative">
			<Button
				unifiedSize="2xs"
				variant="subtle"
				startIcon={{ icon: Settings2 }}
				btnClasses="text-secondary font-normal"
				title="Configure the flow inputs sent with each message"
				onClick={openInputsModal}
			>
				{inFlowTest ? 'Input values' : 'Inputs'}
			</Button>
			{#if modalMissingRequired}
				<span class="absolute -top-0.5 -right-0.5 w-2 h-2 bg-yellow-500 rounded-full"></span>
			{/if}
		</div>
	{/if}
	{#if modelWiring && showModelButton}
		<!-- `runInputs`, not `effectiveInputs`: a stored effort the model rejects is dropped
		     before the run, and the button must not name one the run will not send. -->
		<FlowChatModelSettings
			wiring={modelWiring}
			values={runInputs}
			setValue={setInputValue}
			{workspace}
		/>
	{/if}
	{#if mcpInputs.length > 0}
		<FlowChatMcpSettings
			inputs={mcpInputs}
			labels={mcpLabels}
			providers={mcpProviders}
			values={effectiveInputs}
			setValue={setInputValue}
			{workspace}
			{subject}
			onConsentPending={(pending) => (mcpConsentPending = pending)}
		/>
	{/if}
	{@render extraSettings?.()}
{/snippet}

<!-- The transcript scroller fills its flex row, which needs a height to resolve
     against. Not every host gives one (the editor's Test-flow panel stacks the
     chat above the job result in an auto-height column), so claim one: enough to
     scroll in once there are messages, and before that enough for the empty-state
     prompt and the composer. -->
<div
	class="flex flex-col h-full flex-1 min-w-0"
	class:min-h-96={chatHost.displayMessages.length > 0}
	class:min-h-64={chatHost.displayMessages.length === 0}
>
	<AIChatDisplay
		bind:this={display}
		messages={chatHost.displayMessages}
		bind:scrollElement
		onTranscriptScroll={handleTranscriptScroll}
		pastChats={[]}
		selectedContext={[]}
		availableContext={[]}
		hideHeader
		hideModeSelector
		{wideLayout}
		{emptyHint}
		footerSettings={modalSchema || showModelButton || extraSettings || mcpInputs.length > 0
			? footerSettings
			: undefined}
		placeholder={$roleCaps.run ? `Send a message to run the ${subject}` : 'Read-only conversation'}
		disabled={!!disabledMessage}
		sendBlockedReason={mcpMissing ? 'Pick your MCP server below to send' : undefined}
		{disabledMessage}
		loadPastChat={() => {}}
		deletePastChat={() => {}}
		saveAndClear={() => {}}
	/>
</div>
