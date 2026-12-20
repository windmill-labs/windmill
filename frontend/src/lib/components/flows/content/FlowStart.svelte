<script lang="ts">
	import { getContext, onDestroy, tick } from 'svelte'
	import { BROWSER } from 'esm-env'
	import { ListRow, Button } from '$lib/components/common'
	import { twMerge } from 'tailwind-merge'
	import {
		COMPOSER_FIELD_RESET,
		composerBoxClass,
		HERO_BOX_CLASS
	} from '../../copilot/chat/composerBox'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { Plus, ListFilter, Clock, GitBranch } from 'lucide-svelte'
	import { copilotInfo } from '$lib/aiStore'
	import OpenInSessionButton from '$lib/components/sessions/OpenInSessionButton.svelte'
	import { push } from '$lib/history.svelte'
	import { useRoleCapabilities, useScheduleLock, useTriggerLock } from '$lib/operatorWriteRights'
	import { sendUserToast } from '$lib/toast'
	import { collectFlowNodes } from '../flowTree'
	import { loadFlowModuleState } from '../flowStateUtils.svelte'
	import type { FlowEditorContext, FlowPanelDetachContext } from '../types'
	import { expenseExample } from './expenseExample'
	import type { TriggerContext } from '$lib/components/triggers'
	import { addedTriggers, openTrigger } from '../testing/flowTriggers'
	import AddTriggersButton from '$lib/components/triggers/AddTriggersButton.svelte'
	import {
		describeTrigger,
		triggerIconMapMono,
		triggerKindLabels,
		type TriggerType
	} from '$lib/components/triggers/utils'
	import { getFlowTestSession } from '../testing/flowTestSession.svelte'
	import { focusInputField } from '../../schema/inputField'

	let {
		start,
		disabledFlowInputs,
		newFlow
	}: {
		start: NonNullable<FlowEditorContext['start']>
		disabledFlowInputs: boolean
		newFlow: boolean
	} = $props()

	const {
		flowStore,
		selectionManager,
		flowStateStore,
		history,
		opWorkspace,
		customUi,
		flowInputEditorState
	} = getContext<FlowEditorContext>('FlowEditorContext')
	const roleCaps = useRoleCapabilities()
	const session = getFlowTestSession()
	const scheduleLock = useScheduleLock()
	const triggerLock = useTriggerLock()
	const { triggersState, triggersCount } = getContext<TriggerContext>('TriggerContext')
	const added = $derived(addedTriggers(triggersState.triggers, !newFlow))

	function open(index: number) {
		openTrigger((id, options) => selectionManager.selectId(id, options), { triggersState }, index)
	}

	function addTrigger(type: TriggerType) {
		open(triggersState.addDraftTrigger(triggersCount, type))
	}
	const panel = getContext<FlowPanelDetachContext | undefined>('flowPanelDetach')
	const ai = $derived(
		BROWSER && window.self === window.top && $copilotInfo.enabled && !$copilotInfo.workspaceDisabled
			? start.aiSource()
			: undefined
	)
	const fields = $derived(Object.keys(flowStore.val.schema?.properties ?? {}).length)
	const welcome = $derived(start.welcome())
	const canUseExample = $derived(
		newFlow &&
			!disabledFlowInputs &&
			$roleCaps.flows !== 'compose' &&
			$roleCaps.run &&
			!fields &&
			!flowStore.val.value.failure_module &&
			!flowStore.val.value.preprocessor_module
	)
	let sessionButton: ReturnType<typeof OpenInSessionButton> | undefined = $state()
	let loading = $state(false)
	let left = false
	onDestroy(() => (left = true))

	async function useExample(event?: Event) {
		if (!canUseExample || loading) return
		loading = true
		try {
			const example = expenseExample()
			const states = await Promise.all(
				collectFlowNodes(example.value).map(
					async ({ module }) =>
						[module.id, await loadFlowModuleState(module, opWorkspace?.())] as const
				)
			)
			if (left || !canUseExample || flowStore.val.value.modules.length) return
			push(history, flowStore.val)
			flowStateStore.val = { ...flowStateStore.val, ...Object.fromEntries(states) }
			flowStore.val.schema = { ...flowStore.val.schema, ...example.schema }
			if (!flowStore.val.summary && customUi?.topBar?.editableSummary !== false)
				flowStore.val.summary = 'Check an expense'
			flowStore.val.value.modules = example.value.modules
			start.exampleHint = 'Test with 1250, then try 1000 to see the other path.'
			selectionManager.selectId('Input', { openPanel: true })
			// A pointer tap should leave the phone keyboard closed.
			if (event instanceof MouseEvent && event.detail === 0) {
				await tick()
				focusInputField(session?.inputForm?.().element)
			}
		} catch (error) {
			sendUserToast(error instanceof Error ? error.message : 'Could not load the example.', true)
		} finally {
			loading = false
		}
	}
</script>

{#snippet exampleButton()}
	{#if canUseExample}
		<Button
			unifiedSize="sm"
			variant="subtle"
			{loading}
			onClick={useExample}
			startIcon={{ icon: GitBranch }}
			title="Try an expense check with sample amounts. No setup needed.">Try an example</Button
		>
	{/if}
{/snippet}

<div
	class={['mx-auto flex w-full max-w-xl shrink-0 flex-col gap-4 p-4', welcome && 'mt-auto pb-0']}
>
	{#if ai}
		<div data-composer-box class={twMerge(composerBoxClass(), HERO_BOX_CLASS)}>
			<TextInput
				underlyingInputEl="textarea"
				unifiedHeight={false}
				autosizeParams={{ minHeight: 52, maxHeight: 144 }}
				class={twMerge(COMPOSER_FIELD_RESET, 'resize-none px-3')}
				inputProps={{
					'aria-label': 'Describe your flow',
					placeholder: 'What would you like to automate?',
					rows: 2,
					onkeydown: (event: KeyboardEvent) => {
						if (
							event.key !== 'Enter' ||
							event.isComposing ||
							event.shiftKey ||
							!start.prompt.trim()
						)
							return
						event.preventDefault()
						event.stopPropagation()
						void sessionButton?.open()
					}
				}}
				bind:value={start.prompt}
			/>
			<div class="flex flex-wrap items-center justify-between gap-1 px-2 pb-2">
				{@render exampleButton()}
				<div class="ml-auto">
					<OpenInSessionButton
						bind:this={sessionButton}
						source={{ ...ai, seedPrompt: start.prompt.trim() || undefined }}
						label="Start with AI"
						tooltip="Open this draft in an AI session and review your message before sending"
						btnProps={{ iconOnly: false, unifiedSize: 'sm', variant: 'default' }}
					/>
				</div>
			</div>
		</div>
	{:else if canUseExample}
		<div class="flex justify-center">{@render exampleButton()}</div>
	{/if}
	{#if !welcome}
		<div class="flex flex-col gap-1">
			{#if start.openPicker}
				<ListRow
					onClick={async () => {
						start.openEditor()
						panel?.close()
						await tick()
						start.openPicker?.()
					}}
				>
					{#snippet icon()}<Plus size={16} class="text-secondary" />{/snippet}
					{#snippet title()}Add first step{/snippet}
					{#snippet subtitle()}
						<span class="text-secondary">
							{$roleCaps.flows === 'compose'
								? 'Use a script or add logic.'
								: 'Use an app, code or logic.'}
						</span>
					{/snippet}
				</ListRow>
			{/if}
			{#if !disabledFlowInputs}
				<ListRow
					onClick={() => {
						if (!fields) $flowInputEditorState = { action: 'add' }
						selectionManager.selectId('Input', { openPanel: true })
					}}
				>
					{#snippet icon()}<ListFilter size={16} class="text-secondary" />{/snippet}
					{#snippet title()}{fields ? 'Edit inputs' : 'Add an input'}{/snippet}
					{#snippet subtitle()}
						<span class="text-secondary">
							{fields
								? `${fields} ${fields === 1 ? 'field' : 'fields'} in the form`
								: 'Ask for values when the flow runs.'}
						</span>
					{/snippet}
				</ListRow>
			{/if}
			{#if customUi?.triggers !== false && (!$triggerLock || !$scheduleLock)}
				<!-- This panel stands in for Flow details until the flow has a step, so it lists the
				     triggers itself: the triggers panel shows one trigger, not a list. -->
				{#each added as trigger (trigger)}
					{@const Icon = triggerIconMapMono[trigger.type]}
					{@const description = describeTrigger(trigger)}
					<ListRow onClick={() => open(triggersState.triggers.indexOf(trigger))}>
						{#snippet icon()}<Icon size={16} class="text-secondary" />{/snippet}
						{#snippet title()}{triggerKindLabels[trigger.type]}{/snippet}
						{#snippet subtitle()}
							{#if description}<span class="text-secondary">{description}</span>{/if}
						{/snippet}
					</ListRow>
				{/each}
				<AddTriggersButton isEditor class="h-auto w-full" onAddDraftTrigger={addTrigger}>
					<ListRow class="rounded-md text-left transition-colors hover:bg-surface-hover">
						{#snippet icon()}<Clock size={16} class="text-secondary" />{/snippet}
						{#snippet title()}{$triggerLock ? 'Add a schedule' : 'Add a trigger'}{/snippet}
						{#snippet subtitle()}
							<span class="text-secondary">
								{$triggerLock
									? 'Choose when the flow should run.'
									: $scheduleLock
										? 'Run when an event occurs.'
										: 'Run on a schedule or event.'}
							</span>
						{/snippet}
					</ListRow>
				</AddTriggersButton>
			{/if}
		</div>
	{/if}
</div>
