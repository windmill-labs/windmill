<script lang="ts">
	import { getContext, tick, type Component } from 'svelte'
	import { TextCursorInput, MessageSquare, Plus } from 'lucide-svelte'
	import { createFloatingActions, type ComputeConfig } from 'svelte-floating-ui'
	import { flip, offset, shift } from 'svelte-floating-ui/dom'
	import { Button } from '$lib/components/common'
	import Disposable from '$lib/components/common/drawer/Disposable.svelte'
	import { overlayPortalTarget } from '$lib/components/common/overlayHost.svelte'
	import Portal from '$lib/components/Portal.svelte'
	import InsertModuleInner from '$lib/components/flows/map/InsertModuleInner.svelte'
	import type { FlowEditorContext } from '$lib/components/flows/types'
	import {
		addedTriggers,
		openTrigger,
		startLabel,
		startTriggerIndex
	} from '$lib/components/flows/testing/flowTriggers'
	import { FLOW_OVERVIEW_ID, type SelectIntentOptions } from '../../selectionUtils.svelte'
	import { getTriggerInfo } from '$lib/components/runs/JobDetailFieldConfig'
	import type { TriggerContext } from '$lib/components/triggers'
	import AddTriggersButton from '$lib/components/triggers/AddTriggersButton.svelte'
	import { triggerIconMapMono, type TriggerType } from '$lib/components/triggers/utils'
	import { useScheduleLock, useTriggerLock } from '$lib/operatorWriteRights'
	import { clickOutside } from '$lib/utils'
	import { getFlowRunStatusContext } from '../../flowRunStatus.svelte'
	import type { GraphEventHandlers } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	import { NODE } from '../../util'

	interface Props {
		eventHandlers: GraphEventHandlers
		editMode: boolean
		newFlow?: boolean
		disableAi?: boolean
		/** Says how the flow starts. Off where a separate node above already says it. */
		showTriggers: boolean
		/** The input names to list. Unset when they are not known. */
		inputs?: string[]
		chat?: boolean
		/** Fills its container, for a list, instead of taking a graph node's place. */
		inline?: boolean
	}

	let {
		eventHandlers,
		editMode,
		newFlow = false,
		disableAi = false,
		showTriggers,
		inputs,
		chat = false,
		inline = false
	}: Props = $props()

	const { selectionManager } = getGraphContext()
	const editor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const triggerContext = getContext<TriggerContext | undefined>('TriggerContext')
	const flowRunStatus = getFlowRunStatusContext()
	const scheduleLock = useScheduleLock()
	const triggerLock = useTriggerLock()

	const editing = $derived(editMode && !!editor)
	const runJob = $derived(editMode ? undefined : flowRunStatus?.flowJob)
	const deployed = $derived(
		editing ? (editor?.deployedPath ? !!editor.deployedPath() : !newFlow) : true
	)
	const triggers = $derived(triggerContext?.triggersState.triggers ?? [])
	const added = $derived(addedTriggers(triggers, deployed))
	const runTrigger = $derived(runJob ? getTriggerInfo(runJob) : undefined)

	const start = $derived(startLabel(triggers, deployed))
	const manualRun = $derived(runJob?.trigger_kind === 'ui')
	const triggerText = $derived(
		chat
			? 'Chat message'
			: runJob
				? manualRun
					? 'Started manually'
					: (runTrigger?.type ?? '')
				: start.label
	)
	const triggerIcons: Component<any>[] = $derived.by(() => {
		if (chat) return [MessageSquare]
		if (runJob) return runTrigger?.icon ? [runTrigger.icon] : []
		const types = [...new Set(added.map((t) => t.type))]
		return types.slice(0, 3).flatMap((t) => (triggerIconMapMono[t] ? [triggerIconMapMono[t]] : []))
	})
	const triggerTitle = $derived(
		runJob
			? manualRun
				? 'Started from Windmill'
				: `Started by ${runTrigger?.type}${runTrigger?.detail ? `: ${runTrigger.detail}` : ''}`
			: chat
				? 'Starts from a chat message'
				: start.detail
	)
	const canAddTrigger = $derived(
		editing && !chat && editor?.customUi?.triggers !== false && (!$triggerLock || !$scheduleLock)
	)
	// A viewer without the flow's triggers, or a run that does not record what started it, has
	// nothing true to say about how it starts.
	const triggerRow = $derived(
		chat || (showTriggers && (editing || (runJob ? !!runTrigger : !!triggerContext)))
	)
	// A flow with no inputs shows none, unless the node would be empty without the row.
	const inputRow = $derived(!chat && (!!inputs?.length || !triggerRow))
	const inputText = $derived(inputs?.length ? inputs.join(', ') : inputs ? 'No inputs' : 'Inputs')

	let pickerOpen = $state(false)
	let pickerDisposable: Disposable | undefined = $state(undefined)
	// Disposable joins the overlay stack through its methods, not by watching `open`.
	function setPicker(open: boolean) {
		pickerOpen = open
		if (open) pickerDisposable?.openDrawer()
		else pickerDisposable?.closeDrawer()
	}
	const floatingConfig: ComputeConfig = {
		strategy: 'fixed',
		placement: 'bottom',
		middleware: [offset(8), flip(), shift({ padding: 8 })],
		autoUpdate: true
	}
	const [floatingRef, floatingContent] = createFloatingActions(floatingConfig)
	const pickerTarget = overlayPortalTarget('#flow-editor')

	function openTriggers() {
		if (chat) return openInputs()
		const select = (id: string, options: SelectIntentOptions) => eventHandlers.select(id, options)
		const index = triggerContext ? startTriggerIndex(triggers, deployed) : undefined
		if (!triggerContext || index === undefined) {
			// A new flow's welcome is its overview too: leaving it puts the start panel, which
			// lists and adds triggers, beside the graph.
			editor?.start?.openEditor()
			return select(FLOW_OVERVIEW_ID, { openPanel: true })
		}
		openTrigger(select, triggerContext, index)
	}

	function openInputs() {
		eventHandlers.select('Input', { openPanel: true })
	}

	async function addDraftTrigger(type: TriggerType) {
		if (!triggerContext) return
		const index = triggerContext.triggersState.addDraftTrigger(triggerContext.triggersCount, type)
		// A scheduled poll goes on in the trigger-script picker, which the panel would cover.
		eventHandlers.select('Trigger', { openPanel: type !== 'poll' })
		await tick()
		triggerContext.triggersState.selectedTriggerIndex = index
	}
</script>

<div
	class={inline ? 'w-full' : 'relative'}
	style:width={inline ? undefined : `${NODE.width}px`}
	style:height={inline ? undefined : `${NODE.height}px`}
	use:floatingRef
>
	<!-- In the graph it takes one step's place: a second row grows upwards, into the space above. -->
	<div
		class={[
			'flex flex-col rounded-md border bg-surface-tertiary p-0.5 text-xs text-primary',
			!inline && 'absolute inset-x-0 bottom-0'
		]}
	>
		{#if triggerRow}
			<div class="flex min-w-0 items-center">
				{#if runJob && !chat}
					<div class="flex h-7 min-w-0 flex-1 items-center gap-2 px-3" title={triggerTitle}>
						{#each triggerIcons as Icon, i (i)}
							<Icon size={14} class="shrink-0 text-secondary" />
						{/each}
						<span class="truncate">{triggerText}</span>
					</div>
				{:else}
					<Button
						variant="subtle"
						unifiedSize="sm"
						selected={selectionManager?.isNodeSelected(chat ? 'Input' : 'Trigger')}
						wrapperClasses="min-w-0 flex-1"
						btnClasses="w-full min-w-0 justify-start font-normal"
						title={triggerTitle}
						onClick={openTriggers}
					>
						{#each triggerIcons as Icon, i (i)}
							<Icon size={14} class="shrink-0 text-secondary" />
						{/each}
						<span class="truncate">{triggerText}</span>
					</Button>
				{/if}
				{#if canAddTrigger}
					<AddTriggersButton
						isEditor
						placement="bottom-end"
						onAddDraftTrigger={addDraftTrigger}
						onAddScheduledPoll={() => setPicker(true)}
					>
						<!-- An icon alone: "Add trigger" spelled out read as if the flow had none. -->
						<Button
							variant="subtle"
							unifiedSize="sm"
							startIcon={{ icon: Plus }}
							iconOnly
							nonCaptureEvent
							aria-label={$triggerLock ? 'Add schedule' : 'Add trigger'}
							title={$triggerLock
								? 'Add schedule: run on a schedule'
								: $scheduleLock
									? 'Add trigger: run when an event occurs'
									: 'Add trigger: run on a schedule or when an event occurs'}
						/>
					</AddTriggersButton>
				{/if}
			</div>
		{/if}
		{#if inputRow}
			<Button
				variant="subtle"
				unifiedSize="sm"
				selected={selectionManager?.isNodeSelected('Input')}
				wrapperClasses="min-w-0"
				btnClasses="w-full min-w-0 justify-start font-normal text-secondary"
				title={inputs?.length ? `Inputs: ${inputText}` : 'View flow inputs'}
				onClick={openInputs}
			>
				<TextCursorInput size={14} class="shrink-0" />
				<span class={['truncate', { 'text-primary': inputs?.length }]}>{inputText}</span>
			</Button>
		{/if}
	</div>
</div>

<Disposable bind:open={pickerOpen} bind:this={pickerDisposable}>
	{#snippet children()}
		{#if pickerOpen}
			<Portal target={pickerTarget()}>
				<!-- Not a Popover: the menu item that opens it closes first, so there is no trigger
				     element to bind to. -->
				<div
					class="border rounded-lg shadow-lg bg-surface z5000 p-2 h-[400px]"
					use:floatingContent
					use:clickOutside={{ onClickOutside: () => setPicker(false) }}
				>
					<InsertModuleInner
						small
						{disableAi}
						on:new={(e) => {
							setPicker(false)
							eventHandlers.insert({
								index: 0,
								kind: 'trigger',
								inlineScript: e.detail.inlineScript
							})
							eventHandlers.simplifyFlow(true)
						}}
						on:pickScript={(e) => {
							setPicker(false)
							eventHandlers.insert({ index: 0, kind: 'trigger', script: e.detail })
							eventHandlers.simplifyFlow(true)
						}}
						kind="trigger"
					/>
				</div>
			</Portal>
		{/if}
	{/snippet}
</Disposable>
