<script lang="ts">
	import { twMerge } from 'tailwind-merge'
	import { Button, ListRow } from '$lib/components/common'
	import { Plus, RotateCcw } from 'lucide-svelte'
	import {
		describeTrigger,
		triggerIconMapMono,
		triggerKindLabels,
		type Trigger,
		type TriggerType
	} from './utils'
	import AddTriggersButton from './AddTriggersButton.svelte'
	import TriggerLabel from './TriggerLabel.svelte'
	import DeleteTriggerButton from './DeleteTriggerButton.svelte'

	interface Props {
		selectedTrigger?: number
		triggers: Trigger[]
		/** Offers the scheduled poll, which only a flow being edited can add: it is the flow's first step. */
		isEditor: boolean
		webhookToken?: number
		emailToken?: number
		onSelect: (trigger: number) => void
		onAddDraftTrigger: (type: TriggerType) => void
		onDeleteDraft: (triggerIndex: number) => void
		onReset: (triggerIndex: number) => void
	}

	let {
		selectedTrigger,
		triggers,
		isEditor,
		webhookToken,
		emailToken,
		onSelect,
		onAddDraftTrigger,
		onDeleteDraft,
		onReset
	}: Props = $props()

	function subtitle(trigger: Trigger): string {
		switch (trigger.type) {
			case 'webhook':
				return 'When an app calls its URL'
			case 'default_email':
				return 'When an email arrives at its address'
			case 'cli':
				return 'When you run it from a terminal'
			case 'poll':
				return 'When a scheduled check finds new items'
		}
		return describeTrigger(trigger) ?? 'Not set up yet'
	}
</script>

<div class="flex flex-col gap-1">
	<div class="flex justify-start px-2 py-1">
		<AddTriggersButton {onAddDraftTrigger} {isEditor}>
			<Button
				aiId="add-trigger"
				aiDescription="Add a new trigger"
				unifiedSize="sm"
				nonCaptureEvent
				variant="default"
				startIcon={{ icon: Plus }}
			>
				Add trigger
			</Button>
		</AddTriggersButton>
	</div>
	{#each triggers as trigger, index (trigger)}
		{@const Icon = triggerIconMapMono[trigger.type]}
		{@const tokens =
			trigger.type === 'webhook'
				? webhookToken
				: trigger.type === 'default_email'
					? emailToken
					: undefined}
		{@const detail = tokens
			? `${subtitle(trigger)} · ${tokens} ${tokens === 1 ? 'token' : 'tokens'}`
			: subtitle(trigger)}
		{@const builtin =
			trigger.type === 'webhook' || trigger.type === 'default_email' || trigger.type === 'cli'}
		{#snippet secondary()}{detail}{/snippet}
		{#snippet actions()}
			{#if trigger.isDraft}
				<DeleteTriggerButton {trigger} onDelete={() => onDeleteDraft(index)} small />
			{:else if trigger.draftConfig}
				<Button
					unifiedSize="xs"
					variant="subtle"
					startIcon={{ icon: RotateCcw }}
					iconOnly
					title="Reset changes"
					onClick={() => onReset(index)}
				/>
			{/if}
		{/snippet}
		<ListRow
			class={twMerge('py-2', selectedTrigger === index && 'bg-surface-accent-selected')}
			onClick={() => onSelect(index)}
			aiId={`trigger-${trigger.id}`}
			aiDescription={`See ${trigger.type} triggers`}
			subtitle={secondary}
			trailing={!builtin && (trigger.isDraft || trigger.draftConfig) ? actions : undefined}
		>
			{#snippet icon()}<Icon size={16} class="text-secondary" />{/snippet}
			{#snippet title()}
				<TriggerLabel {trigger} label={triggerKindLabels[trigger.type]} />
			{/snippet}
		</ListRow>
	{/each}
</div>
