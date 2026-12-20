<script lang="ts">
	import HostWindow from '$lib/components/common/HostWindow.svelte'
	import { Button, Kbd } from '$lib/components/common'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import { getContext, untrack, onMount, tick } from 'svelte'
	import FlowCard from '../common/FlowCard.svelte'
	import FlowInputsRow from './FlowInputsRow.svelte'
	import type { FlowEditorContext } from '../types'
	import FlowInputSource from './FlowInputSource.svelte'
	import { sendUserToast } from '$lib/toast'
	import EditableSchemaForm from '$lib/components/EditableSchemaForm.svelte'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import FlowInputViewer from '$lib/components/FlowInputViewer.svelte'
	import {
		CornerDownLeft,
		Plus,
		Braces,
		Import,
		TextCursorInput,
		Check,
		X,
		Settings2,
		MessageSquare,
		EllipsisVertical
	} from 'lucide-svelte'
	import {
		type SchemaDiff,
		getFullPath,
		getNestedProperty,
		schemaFromDiff,
		computeDiff
	} from '$lib/components/schema/schemaUtils.svelte'
	import { DynamicInput, isMac } from '$lib/utils'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import type { AiAgent, InputTransform, ScriptLang } from '$lib/gen'
	import Toggle from '$lib/components/Toggle.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import { AI_AGENT_SCHEMA } from '../flowInfers'
	import { AGENT_HISTORY_KEYS, DEFAULT_AGENT_MEMORY, keepsManagedMemory } from '../agentFormFields'
	import { nextId } from '../flowModuleNextId'
	import { fetchAgentWithDraft, normalizeAgentRef } from '../linkedAgentDrafts'
	import type { AIAgentConfig } from '../agentResourceUtils'
	import FlowChat from '../conversations/FlowChat.svelte'
	import { SPECIAL_MODULE_IDS } from '$lib/components/copilot/chat/shared'
	import { useUiIntent } from '$lib/components/copilot/chat/flow/useUiIntent'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { getEditorStoragePath } from '$lib/components/editorStoragePathContext'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { FLOW_INPUT_PANEL_INTENT } from '../testing/TestFlowButton.svelte'
	import { runLabel } from '../testing/runLabel'
	import { savedInputItems } from '../testing/savedInputs.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()

	interface Props {
		noEditor: boolean
		disabled: boolean
		onTestFlow?: (conversationId?: string) => Promise<string | undefined>
		/** Read only where the flow is tested from a drawer, which takes the run key while open. */
		previewOpen?: boolean
		flowModuleSchemaMap?: import('../map/FlowModuleSchemaMap.svelte').default
		/** A row of Flow details instead of a card: the options beside the label, Add field under
		 * the fields. */
		inline?: boolean
	}

	let {
		noEditor,
		disabled,
		onTestFlow,
		previewOpen = false,
		flowModuleSchemaMap = undefined,
		inline = false
	}: Props = $props()
	const Card = $derived(inline ? FlowInputsRow : FlowCard)

	// With a test session, the editor's Test flow is what runs the flow, by click and by key:
	// this form then starts no run of its own.
	const testSession = getFlowTestSession()
	const storagePath = getEditorStoragePath()
	const {
		flowStore,
		flowStateStore,
		previewArgs,
		pathStore,
		initialPathStore,
		fakeInitialPath,
		flowInputEditorState,
		start,
		opWorkspace
	} = getContext<FlowEditorContext>('FlowEditorContext')
	// Acting workspace when the flow editor runs in an AI session; else the nav workspace.
	let opWs = $derived(opWorkspace?.() ?? $operatingWorkspace)

	// Get diffManager from the graph
	const diffManager = $derived(flowModuleSchemaMap?.getDiffManager())

	// Use pending schema from diffManager when in diff mode, otherwise use flowStore
	const effectiveSchema = $derived(diffManager?.currentInputSchema ?? flowStore.val.schema)
	// SchemaForm can reorder its properties, even where an embed owns the schema.
	const testSchema = $derived(disabled ? $state.snapshot(effectiveSchema) : undefined)

	// Detect if we're in "review mode" (AI has made schema changes that are pending)
	const hasAiSchemaChanges = $derived(
		Boolean(
			diffManager?.moduleActions[SPECIAL_MODULE_IDS.INPUT]?.pending &&
				diffManager?.beforeFlow?.schema
		)
	)

	let showChatSetup = $state(false)
	const agents = $derived(flowStore.val.value.modules.filter((m) => m.value.type === 'aiagent'))
	let chatPanelTab = $state<'chat' | 'fields'>('chat')
	let flowChat = $state<FlowChat>()
	useUiIntent(FLOW_INPUT_PANEL_INTENT, {
		openTab: async (tab) => {
			if (tab !== 'chat') return
			chatPanelTab = 'chat'
			await tick()
			flowChat?.focusInput()
		}
	})
	let editingField = $state<{ name?: string }>()
	let fieldToDelete = $state<string>()
	const pendingFieldChange = $derived(!!editingField || fieldToDelete !== undefined)
	const emptyForm = $derived(!Object.keys(flowStore.val.schema?.properties ?? {}).length)
	let previewSchema: Record<string, any> | undefined = $state(undefined)
	let inputForm = $state<HTMLDivElement>()
	let exampleHint = $state<string>()
	onMount(() => {
		if ($flowInputEditorState?.action === 'add') {
			$flowInputEditorState = undefined
			if (!disabled && !flowStore.val.value.chat_input_enabled) editingField = {}
		}
		if (start?.exampleHint) {
			exampleHint = start.exampleHint
			start.exampleHint = undefined
		}
		const registration = () => ({ element: inputForm, valid: isValid })
		if (testSession) {
			testSession.inputForm = registration
			testSession.pendingInputEdit = () =>
				pendingFieldChange
					? 'field'
					: previewSchema || $flowInputEditorState || showChatSetup
						? 'preview'
						: undefined
		}
		return () => {
			if (testSession) {
				testSession.pendingInputEdit = undefined
				// Flow details registers its own form and may mount first.
				if (testSession.inputForm === registration) testSession.inputForm = undefined
			}
			$flowInputEditorState = undefined
		}
	})
	let diff: Record<string, SchemaDiff> = $state({})
	let isValid = $state(true)
	let dynCode: string | undefined = $state(undefined)
	let dynLang: ScriptLang | undefined = $state(undefined)

	// Set up review mode when AI has made schema changes that are pending
	$effect(() => {
		hasAiSchemaChanges
		diffManager?.beforeFlow?.schema
		flowStore.val.schema
		untrack(() => {
			if (hasAiSchemaChanges) {
				const selectedSchema = structuredClone($state.snapshot(diffManager!.beforeFlow!.schema))
				diff = computeDiff(flowStore.val.schema, selectedSchema)
				previewSchema = schemaFromDiff(diff, selectedSchema)
				if (Object.values(diff).every((d) => d.diff === 'same')) {
					diffManager?.acceptModule(SPECIAL_MODULE_IDS.INPUT, flowStore)
				}
			}
		})
	})

	$effect(() => {
		if (!hasAiSchemaChanges) {
			previewSchema = undefined
			diff = {}
		}
	})

	function handleKeydown(event: KeyboardEvent) {
		if ($flowInputEditorState || pendingFieldChange || event.key !== 'Enter') return
		if (event.metaKey || event.ctrlKey) {
			if ($roleCaps.run && !testSession && !previewOpen) onTestFlow?.(undefined)
		} else if (hasAiSchemaChanges) {
			diffManager?.acceptModule(SPECIAL_MODULE_IDS.INPUT, flowStore)
			event.stopPropagation()
			event.preventDefault()
		}
	}

	function handleChangeInReviewMode(
		arg: { label: string; nestedParent: any | undefined },
		action: 'accept' | 'reject'
	) {
		// Accept: source=flowStore.val.schema (current), target=beforeSchema
		// Reject: source=beforeSchema, target=flowStore.val.schema (current)
		const beforeSchema = diffManager?.beforeFlow?.schema
		const sourceSchema = action === 'accept' ? flowStore.val.schema : beforeSchema
		const targetSchema = action === 'accept' ? beforeSchema : flowStore.val.schema

		if (!beforeSchema || !sourceSchema || !targetSchema) return

		const path = getFullPath(arg)
		const parentPath = path.slice(0, -1)

		const getSchemaAtPath = (schema: Record<string, any>) =>
			parentPath.length === 0 ? schema : getNestedProperty(schema, parentPath, 'properties')

		const getProperties = (schema: Record<string, any>) => getSchemaAtPath(schema)?.properties

		const sourceProperties = getProperties(sourceSchema)
		const targetProperties = getProperties(targetSchema)
		const targetSchemaAtPath = getSchemaAtPath(targetSchema)
		const sourceValue = sourceProperties?.[arg.label]

		if (sourceValue !== undefined) {
			if (targetProperties) {
				targetProperties[arg.label] = structuredClone($state.snapshot(sourceValue))
				if (targetSchemaAtPath?.order && !targetSchemaAtPath.order.includes(arg.label)) {
					targetSchemaAtPath.order.push(arg.label)
				}
			}
		} else {
			if (targetProperties && arg.label in targetProperties) {
				delete targetProperties[arg.label]
				if (targetSchemaAtPath?.order) {
					targetSchemaAtPath.order = targetSchemaAtPath.order.filter((x: string) => x !== arg.label)
				}
			}
		}

		if (action === 'accept') {
			diffManager.beforeFlow.schema = { ...beforeSchema }
		} else {
			flowStore.val.schema = { ...flowStore.val.schema }
		}
	}

	async function runFlowWithMessage(
		message: string,
		conversationId: string,
		additionalInputs?: Record<string, any>
	): Promise<string | undefined> {
		previewArgs.val = {
			user_message: message,
			...(additionalInputs ?? {})
		}
		const jobId = await onTestFlow?.(conversationId)
		return jobId
	}

	/**
	 * Add the flow input the agent's `user_attachments` reads, and return its name. Chat
	 * mode means files dropped in the composer, and that only works through a flow input —
	 * so it is set up with the message and the memory rather than left to be discovered.
	 */
	function addAttachmentsInput(): string {
		const schema = (flowStore.val.schema ?? {}) as Record<string, any>
		const properties: Record<string, any> = (schema.properties ??= {})
		let name = 'files'
		for (let i = 2; name in properties; i++) name = `files_${i}`
		properties[name] = {
			type: 'array',
			items: { type: 'object', resourceType: 's3object' },
			description: 'Images or PDFs for the agent to read'
		}
		flowStore.val.schema = schema
		return name
	}

	// The step panel seeds an array-typed field with [] and undefined persists as null
	// through JSON round-trips, so both count as nothing configured.
	function isEmptyAgentChatInputValue(value: unknown): boolean {
		return value == null || value === '' || (Array.isArray(value) && value.length === 0)
	}

	/**
	 * Memory and streaming of a linked agent are the resource's, so enabling chat mode cannot
	 * set them. Read the agent, its draft first, and say what the chat will lack.
	 */
	async function warnIfLinkedAgentCannotChat(path: string) {
		if (!opWs) return
		let args: AIAgentConfig
		try {
			const { response, draft } = await fetchAgentWithDraft(path, opWs)
			args = draft?.args ?? ((response.value ?? {}) as AIAgentConfig)
		} catch {
			// Unreadable here means unreadable at run time too; that run reports it.
			return
		}
		const missing: string[] = []
		if (!keepsManagedMemory(args.memory)) missing.push('memory')
		if (args.streaming !== true) missing.push('streaming')
		if (missing.length > 0) {
			sendUserToast(
				`The linked agent ${path} has ${missing.join(' and ')} off. The chat needs both; turn them on in the agent.`,
				true
			)
		}
	}

	function enableChatMode() {
		showChatSetup = false
		if (disabled || flowStore.val.value.chat_input_enabled) return
		chatPanelTab = 'chat'
		flowStore.val.value.chat_input_enabled = true

		// The chat fills the flow's form rather than standing in for it: all it needs is a
		// `user_message` string, which the server requires under that exact argument name.
		// Every other input stays — the composer drives the ones an agent field reads, and
		// the rest are asked for in the Configure-inputs modal.
		const schema = flowStore.val.schema ?? {}
		const properties = { ...(schema.properties ?? {}) }
		// Only a string can carry the message; anything else here cannot be what chat sends.
		if (properties['user_message']?.type !== 'string') {
			properties['user_message'] = { type: 'string', description: 'Message from user' }
		}
		const required: string[] = Array.isArray(schema.required) ? schema.required : []
		flowStore.val.schema = {
			$schema: 'https://json-schema.org/draft/2020-12/schema',
			...schema,
			type: 'object',
			properties,
			required: required.includes('user_message') ? required : [...required, 'user_message']
		}

		if (agents.length === 0) {
			// No AI agent exists, so create one reading the chat's user message
			const aiAgentId = nextId(flowStateStore.val, flowStore.val)
			flowStore.val.value.modules = [
				...flowStore.val.value.modules,
				{
					id: aiAgentId,
					value: {
						type: 'aiagent',
						tools: [],
						input_transforms: Object.keys(AI_AGENT_SCHEMA.properties ?? {}).reduce(
							(accu, key) => {
								if (key === 'user_message') {
									accu[key] = { type: 'javascript', expr: 'flow_input.user_message' }
								} else if (key === 'user_attachments') {
									accu[key] = { type: 'javascript', expr: `flow_input.${addAttachmentsInput()}` }
								} else if (key === 'memory') {
									accu[key] = { type: 'static', value: structuredClone(DEFAULT_AGENT_MEMORY) }
								} else if (key === 'streaming') {
									accu[key] = { type: 'static', value: true }
								} else if (!(AGENT_HISTORY_KEYS as readonly string[]).includes(key)) {
									accu[key] = {
										type: 'static',
										value: undefined
									}
								}
								return accu
							},
							{} as AiAgent['input_transforms']
						)
					}
				}
			]
			sendUserToast(
				'Chat mode enabled. AI agent created with user message and attachments inputs, managed memory on and streaming turned on.',
				false
			)
		} else if (agents.length === 1) {
			// Exactly one AI agent exists: fill in defaults only for inputs the
			// user hasn't configured, so re-enabling chat mode on an already
			// configured agent doesn't clobber a custom user_message expression.
			const aiAgent = agents[0]
			const value = aiAgent.value as AiAgent

			// Degenerate shapes the input form can produce without deliberate
			// configuration count as unconfigured: empty static value, blank JS
			// expression (the JS toggle seeds a bare backtick pair), or an AI
			// transform (meaningless for the chat input).
			const isUnconfigured = (transform: InputTransform | undefined) =>
				transform === undefined ||
				(transform.type === 'static' && isEmptyAgentChatInputValue(transform.value)) ||
				(transform.type === 'javascript' && transform.expr.replaceAll('`', '').trim() === '') ||
				transform.type === 'ai'

			const applied: string[] = []
			if (isUnconfigured(value.input_transforms['user_message'])) {
				value.input_transforms['user_message'] = {
					type: 'javascript',
					expr: 'flow_input.user_message'
				}
				applied.push('user message input')
			}

			if (isUnconfigured(value.input_transforms['user_attachments'])) {
				value.input_transforms['user_attachments'] = {
					type: 'javascript',
					expr: `flow_input.${addAttachmentsInput()}`
				}
				applied.push('attachments input')
			}

			// A linked step's brain lives in the agent resource: the worker overlays only the
			// flow-local keys from the step, so a memory or streaming transform written here
			// would be ignored. Those are checked on the agent itself below instead.
			const linkedAgent = value.agent ? normalizeAgentRef(value.agent) : undefined
			if (linkedAgent === undefined) {
				// `off` is the first oneOf variant, so a step added by hand carries it without anyone
				// choosing it, and an agent that forgets every turn makes the chat a series of unrelated
				// questions: overwritten, and the toast says so. A step supplying its own history, as
				// previous messages or a legacy manual list, has chosen it and is left alone.
				const memoryIsOff = (transform: InputTransform | undefined) =>
					transform?.type === 'static' &&
					(transform.value as any)?.kind !== 'manual' &&
					!keepsManagedMemory(transform.value)
				const messages = value.input_transforms['previous_messages']
				const suppliesHistory =
					!isUnconfigured(messages) &&
					!(messages?.type === 'static' && !(messages.value as unknown[] | undefined)?.length)

				if (
					!suppliesHistory &&
					(isUnconfigured(value.input_transforms['memory']) ||
						memoryIsOff(value.input_transforms['memory']))
				) {
					value.input_transforms['memory'] = {
						type: 'static',
						value: structuredClone(DEFAULT_AGENT_MEMORY)
					}
					applied.push('managed memory on')
				}

				// Without streaming the chat has no SSE to read, so a turn shows nothing —
				// no thinking, no answer — until the run ends and its rows are written.
				if (
					isUnconfigured(value.input_transforms['streaming']) ||
					(value.input_transforms['streaming']?.type === 'static' &&
						value.input_transforms['streaming'].value === false)
				) {
					value.input_transforms['streaming'] = { type: 'static', value: true }
					applied.push('streaming turned on')
				}
			}

			sendUserToast(
				applied.length > 0
					? `Chat mode enabled. AI agent configured with ${applied.join(' and ')}.`
					: 'Chat mode enabled. Existing AI agent configuration kept unchanged.',
				false
			)
			if (linkedAgent !== undefined) {
				warnIfLinkedAgentCannotChat(linkedAgent)
			}
		}
		// If there are multiple AI agents, don't auto-configure (ambiguous which one to configure)
	}
</script>

<!-- Add svelte:window to listen for keyboard events -->
<HostWindow onkeydown={handleKeydown} />

{#snippet fieldActions(part: 'all' | 'add' | 'menu' = 'all')}
	{@const chat = !!flowStore.val.value?.chat_input_enabled}
	{#if (!chat || chatPanelTab === 'fields') && !previewSchema && !editingField}
		{#if !disabled && part !== 'menu'}
			<Button
				variant={inline ? 'subtle' : 'default'}
				unifiedSize="sm"
				id="add-flow-input-btn"
				startIcon={{ icon: Plus }}
				onClick={() => (editingField = {})}>Add field</Button
			>
		{/if}
		{#if !chat && part !== 'add'}
			{@const conditional = Object.keys(flowStore.val.schema?.properties ?? {}).filter(
				(name) => flowStore.val.schema?.properties?.[name]?.showExpr
			)}
			<DropdownV2
				fixedHeight={false}
				class="{inline
					? 'size-6'
					: 'size-7'} justify-center rounded-md text-primary hover:bg-surface-hover focus-visible:ring-2"
				placement={inline ? 'bottom-start' : 'bottom-end'}
				triggerLabel="Input options"
				items={async () => [
					{
						displayName: 'Fill test inputs…',
						description: 'Use example values for this test',
						icon: TextCursorInput,
						action: () => ($flowInputEditorState = { action: 'fill' })
					},
					{
						displayName: 'Edit test values as JSON…',
						icon: Braces,
						action: () => ($flowInputEditorState = { action: 'values' })
					},
					...(await savedInputItems({
						flowStore,
						previewArgs,
						session: testSession,
						workspace: opWs,
						path: $initialPathStore
					})),
					{
						displayName: 'Import fields…',
						description: 'Review fields from an example',
						icon: Import,
						hide: disabled,
						separatorTop: true,
						action: () => ($flowInputEditorState = { action: 'import' })
					},
					{
						displayName: 'Edit conditional field',
						hide: disabled || !conditional.length,
						submenuItems: conditional.map((name) => ({
							displayName: name,
							action: () => (editingField = { name })
						}))
					},
					{
						displayName: 'Edit schema JSON…',
						icon: Braces,
						hide: disabled,
						action: () => ($flowInputEditorState = { action: 'schema' })
					},
					{
						displayName: 'Enable chat mode…',
						description: 'Run this flow for each message',
						separatorTop: true,
						icon: MessageSquare,
						hide: disabled,
						action: () => (showChatSetup = true)
					}
				]}
			>
				{#snippet buttonReplacement()}
					<EllipsisVertical size={14} />
				{/snippet}
			</DropdownV2>
		{/if}
	{/if}
{/snippet}

{#if $flowInputEditorState && $flowInputEditorState.action !== 'add'}
	<FlowInputSource
		request={$flowInputEditorState}
		{disabled}
		workspace={opWs}
		{isValid}
		onClose={() => ($flowInputEditorState = undefined)}
	/>
{/if}

{#if showChatSetup}
	<Modal
		title="Enable chat mode?"
		bind:open={showChatSetup}
		class="w-full sm:max-w-md"
		manageFocus
		enterConfirms={false}
	>
		{@const message = flowStore.val.schema?.properties?.['user_message']}
		<div class="flex flex-col gap-3 text-xs leading-relaxed">
			<p>
				Each message starts a run. Other inputs stay available in the chat.
				<a
					href="https://www.windmill.dev/docs/core_concepts/ai_agents#chat-mode"
					target="_blank"
					rel="noreferrer"
					class="text-accent hover:underline">Learn more</a
				>
			</p>
			<p>
				{#if agents.length === 0}
					Windmill will add an AI agent step with memory, streaming and file attachments.
				{:else if agents.length === 1}
					Windmill will fill in missing chat inputs for the AI agent and set up memory and streaming
					where available.
				{:else}
					Choose which agent should receive the message by connecting its input to <code
						>user_message</code
					>.
				{/if}
				The <code>user_message</code> text input will be required.
			</p>
			{#if message && message.type !== 'string'}
				<p class="text-amber-700 dark:text-amber-400">
					This replaces your existing <code>user_message</code> field with a text field.
				</p>
			{/if}
			<p class="text-secondary">Turning chat off later keeps the steps and inputs.</p>
		</div>
		{#snippet actions()}
			<Button variant="accent" unifiedSize="sm" onClick={enableChatMode}>Enable chat</Button>
		{/snippet}
	</Modal>
{/if}

<Card
	{noEditor}
	title="Flow inputs"
	subtitle={testSession?.inputSource
		? `From run ${runLabel(testSession.inputSource)}`
		: testSession &&
			  $roleCaps.run &&
			  !flowStore.val.value.chat_input_enabled &&
			  !emptyForm &&
			  !editingField &&
			  !previewSchema
			? exampleHint
			: undefined}
>
	{#snippet action()}
		{#if !disabled && flowStore.val.value?.chat_input_enabled}
			<Toggle
				size="xs"
				disabled={!!editingField}
				checked={true}
				on:change={() => {
					flowStore.val.value.chat_input_enabled = false
				}}
				options={{
					right: 'Chat mode',
					rightTooltip: 'Each message runs this flow. Turning chat off keeps its steps and inputs.',
					rightDocumentationLink: 'https://www.windmill.dev/docs/core_concepts/ai_agents#chat-mode'
				}}
			/>
		{:else if !disabled || testSession || onTestFlow}
			<div class="flex items-center gap-2">
				{@render fieldActions(inline ? 'menu' : 'all')}
			</div>
		{/if}
	{/snippet}
	{#if !disabled}
		<div class="flex flex-col h-full">
			{#if flowStore.val.value?.chat_input_enabled}
				<div class="flex flex-col h-full">
					<div class="flex items-center justify-between flex-wrap gap-2 px-4 pb-2">
						<ToggleButtonGroup disabled={!!editingField} bind:selected={chatPanelTab} noWFull>
							{#snippet children({ item })}
								<ToggleButton size="sm" value="chat" label="Chat" icon={MessageSquare} {item} />
								<ToggleButton
									size="sm"
									value="fields"
									label="Edit fields"
									icon={Settings2}
									tooltip="Change field names, types and defaults"
									{item}
								/>
							{/snippet}
						</ToggleButtonGroup>

						<div class="flex items-center gap-1">{@render fieldActions()}</div>
					</div>
					{#if chatPanelTab === 'fields'}
						<p class="px-4 text-xs text-secondary">
							Set values in Chat. Each message sets <code>user_message</code>.
						</p>
						<!-- EditableSchemaForm scrolls internally against `h-full`, so the wrapper has
						     to be bounded (flex-1 min-h-0) or the form grows to content height and
						     spills out of the panel. -->
						<div class="py-2 px-4 flex-1 min-h-0">
							<EditableSchemaForm
								bind:schema={flowStore.val.schema}
								lockedArgs={['user_message']}
								isFlowInput
								showSensitiveToggle
								workspace={opWs}
								editTab={undefined}
								showDynOpt
								deployedFlowPath={$initialPathStore}
								bind:dynCode
								bind:dynLang
								inlineFields
								fieldsOnly
								bind:editingField
								bind:fieldToDelete
							/>
						</div>
					{/if}
					<!-- Hidden rather than unmounted: tearing the chat down destroys its SDK chat,
					     which ends the stream and poller of the turn in flight, so a turn started
					     here would finish server-side with nothing following it and the reader would
					     come back to their own message and no answer. One display class at a time,
					     so the two cannot race in the cascade. -->
					<div class={chatPanelTab === 'fields' ? 'hidden' : 'flex flex-col flex-1 min-h-0'}>
						<FlowChat
							bind:this={flowChat}
							onRunFlow={runFlowWithMessage}
							path={$pathStore || storagePath?.() || ''}
							identity={$initialPathStore || fakeInitialPath}
							conversationKind="test"
							inputSchema={flowStore.val.schema}
							flowModules={flowStore.val.value?.modules}
						/>
					</div>
				</div>
			{:else}
				{#if noEditor && !inline}
					<div class="flex justify-end items-center gap-1 px-4">{@render fieldActions()}</div>
				{/if}
				<div class={inline ? 'min-w-0' : 'py-2 px-4 flex-1 min-h-0'} bind:this={inputForm}>
					<EditableSchemaForm
						bind:schema={flowStore.val.schema}
						isFlowInput
						shouldHideNoInputs={emptyForm && !previewSchema}
						deferRequired={!!testSession && !testSession.showInputErrors && !previewSchema}
						showSensitiveToggle
						workspace={opWs}
						inlineFields
						bind:editingField
						bind:fieldToDelete
						showDynOpt
						deployedFlowPath={$initialPathStore}
						displayWebhookWarning
						editTab={undefined}
						{previewSchema}
						bind:args={previewArgs.val}
						{diff}
						disableDnd={!!previewSchema}
						on:rejectChange={(e) => handleChangeInReviewMode(e.detail, 'reject')}
						on:acceptChange={(e) => handleChangeInReviewMode(e.detail, 'accept')}
						shouldDispatchChanges={true}
						bind:isValid
						bind:dynCode
						bind:dynLang
					>
						{#snippet addProperty()}
							{#if !!previewSchema}
								<div class="flex flex-row items-center gap-2 right-2 justify-end">
									<Button
										unifiedSize="sm"
										variant="accent"
										disabled={!previewSchema}
										shortCut={{ Icon: CornerDownLeft, hide: false, withoutModifier: true }}
										startIcon={{ icon: Check }}
										onClick={() => diffManager?.acceptModule(SPECIAL_MODULE_IDS.INPUT, flowStore)}
									>
										Accept all changes
									</Button>
									<Button
										variant="default"
										unifiedSize="sm"
										title="Discard preview"
										startIcon={{ icon: X }}
										shortCut={{ key: 'esc', withoutModifier: true }}
										onClick={() => diffManager?.rejectModule(SPECIAL_MODULE_IDS.INPUT, flowStore)}
									/>
								</div>
							{/if}
						{/snippet}
						{#snippet runButton()}
							{#if inline && !previewSchema}
								<div class="flex w-full flex-wrap items-center gap-1 text-xs text-secondary">
									{#if emptyForm}
										No inputs yet.
									{/if}
									{@render fieldActions('add')}
									{#if emptyForm && !disabled}
										<Button
											variant="subtle"
											unifiedSize="sm"
											startIcon={{ icon: Import }}
											onClick={() => ($flowInputEditorState = { action: 'import' })}
										>
											Import fields from an example…
										</Button>
									{/if}
									{#if $roleCaps.run && testSession?.hasInputs && !emptyForm}
										<span
											class="ml-auto hidden items-center gap-1 text-2xs sm:flex [@media(pointer:coarse)]:hidden"
										>
											<Kbd small isModifier>{isMac() ? '⌘' : 'Ctrl'}</Kbd><Kbd small>Enter</Kbd>
											{testSession.testThrough
												? `to test up to ${testSession.testThrough}`
												: 'to test'}
										</span>
									{/if}
								</div>
							{:else if emptyForm && !previewSchema}
								<div class="flex items-center flex-wrap gap-1 text-xs text-secondary">
									No inputs yet.
									<Button
										variant="subtle"
										unifiedSize="xs"
										startIcon={{ icon: Import }}
										onClick={() => ($flowInputEditorState = { action: 'import' })}
									>
										Import fields from an example…
									</Button>
								</div>
							{/if}
							{#if !inline && $roleCaps.run && testSession?.hasInputs && !previewSchema && !emptyForm}
								<div
									class="hidden sm:flex w-full items-center justify-end px-4 text-2xs text-primary [@media(pointer:coarse)]:hidden"
								>
									<span class="flex items-center gap-1">
										<Kbd small isModifier>{isMac() ? '⌘' : 'Ctrl'}</Kbd><Kbd small>Enter</Kbd>
										{testSession.testThrough
											? `to test up to ${testSession.testThrough}`
											: 'to test'}
									</span>
								</div>
							{:else if $roleCaps.run && !testSession}
								<div class="w-full flex justify-end pr-5">
									<Button
										variant="accent"
										btnClasses="w-fit"
										disabled={!!previewSchema || !isValid}
										unifiedSize="xs"
										shortCut={{ Icon: CornerDownLeft, hide: false }}
										onClick={() => {
											onTestFlow?.(undefined)
										}}
									>
										Run
									</Button>
								</div>
							{/if}
						{/snippet}
					</EditableSchemaForm>
				</div>
			{/if}
		</div>
	{:else if testSession || onTestFlow}
		<div
			class={inline ? 'flex flex-col gap-3' : 'flex flex-col overflow-y-auto p-4 gap-3'}
			bind:this={inputForm}
		>
			{#if noEditor && !inline}
				<div class="flex justify-end">{@render fieldActions()}</div>
			{/if}
			<SchemaForm
				noVariablePicker
				compact
				workspace={opWs}
				schema={testSchema}
				bind:args={previewArgs.val}
				bind:isValid
				helperScript={DynamicInput.flowHelperScript(
					testSchema?.['x-windmill-dyn-select-code'],
					testSchema?.['x-windmill-dyn-select-lang'],
					$initialPathStore,
					!$roleCaps.code
				)}
			/>
		</div>
	{:else}
		<div class="p-4 border-b">
			<FlowInputViewer schema={effectiveSchema} />
		</div>
	{/if}
</Card>
