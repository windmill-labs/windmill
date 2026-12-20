<script lang="ts">
	import type { FlowEditorContext } from '../types'
	import type { FlowDiffManager } from '../flowDiffManager.svelte'
	import { getContext } from 'svelte'
	import { Badge } from '$lib/components/common'
	import { DollarSign, Settings, StickyNote } from 'lucide-svelte'
	import FlowErrorHandlerItem from './FlowErrorHandlerItem.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import OpenInSessionButton, {
		type OpenInSessionSource
	} from '$lib/components/sessions/OpenInSessionButton.svelte'

	interface Props {
		disableSettings?: boolean
		disableStaticInputs?: boolean
		smallErrorHandler: boolean
		showFlowAiButton?: boolean
		sessionOpen?: OpenInSessionSource
		noteMode?: boolean
		toggleNoteMode?: () => void
		disableAi?: boolean
		diffManager?: FlowDiffManager
		compact?: boolean
		narrow?: boolean
	}

	let {
		disableSettings,
		disableStaticInputs,
		smallErrorHandler,
		showFlowAiButton,
		sessionOpen,
		noteMode,
		toggleNoteMode,
		disableAi,
		diffManager,
		narrow = false,
		compact = false
	}: Props = $props()

	const { selectionManager, flowStore } = getContext<FlowEditorContext>('FlowEditorContext')
	const selectedId = $derived(selectionManager.getSelectedId())
	const variables = $derived(Object.keys(flowStore.val.value.flow_env ?? {}).length)
	const noteAction = $derived(noteMode ? 'Exit note mode' : 'Add a sticky note')
</script>

<div
	class="flex w-max items-center gap-0.5 whitespace-nowrap rounded-md border bg-surface p-1"
	role="group"
	aria-label="Flow tools"
>
	{#if !disableSettings}
		<Button
			unifiedSize="sm"
			startIcon={{ icon: Settings }}
			selected={selectedId?.startsWith('settings')}
			variant="subtle"
			title="Flow settings"
			aria-label="Flow settings"
			iconOnly={narrow && !flowStore.val.value.same_worker}
			onClick={() => selectionManager.selectId('settings')}
		>
			{#if !narrow}Settings{/if}
			{#if flowStore.val.value.same_worker}
				<Badge small color="blue">./shared</Badge>
			{/if}
		</Button>
	{/if}
	<FlowErrorHandlerItem
		{disableAi}
		small={smallErrorHandler}
		{compact}
		{diffManager}
		on:generateStep
	/>
	{#if !disableStaticInputs}
		<Button
			unifiedSize="sm"
			startIcon={{ icon: DollarSign }}
			selected={selectedId === 'constants'}
			variant="subtle"
			title="Environment variables"
			aria-label="Environment variables"
			iconOnly={compact && !variables}
			onClick={() => selectionManager.selectId('constants')}
		>
			{#if !compact}Variables{/if}
			{#if variables}<Badge small color="gray">{variables}</Badge>{/if}
		</Button>
	{/if}
	<Button
		onClick={() => toggleNoteMode?.()}
		iconOnly={compact}
		variant="subtle"
		unifiedSize="sm"
		title={noteAction}
		aria-label={compact ? noteAction : undefined}
		startIcon={{ icon: StickyNote }}
		selected={noteMode}
	>
		{#if !compact}{noteMode ? 'Done' : 'Add note'}{/if}
	</Button>
	{#if showFlowAiButton}
		<OpenInSessionButton source={sessionOpen} deferToHeader />
	{/if}
</div>
