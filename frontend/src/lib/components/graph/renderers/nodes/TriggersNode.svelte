<script lang="ts">
	import { preventDefault, stopPropagation } from 'svelte/legacy'

	import NodeWrapper from './NodeWrapper.svelte'
	import FlowStartNode from './FlowStartNode.svelte'
	import type { FlowModule, TriggersCount } from '$lib/gen'
	import { getContext } from 'svelte'
	import { Maximize2, Minimize2, Calendar } from 'lucide-svelte'
	import { getNodeColorClasses } from '../../util'
	import { setScheduledPollSchedule, type TriggerContext } from '$lib/components/triggers'
	import VirtualItemWrapper from '$lib/components/flows/map/VirtualItemWrapper.svelte'
	import { describeTriggerSchedule, type Trigger } from '$lib/components/triggers/utils'
	import { Button } from '$lib/components/common'
	import type { GraphEventHandlers, SimplifiableFlow } from '../../graphBuilder.svelte'
	import { getGraphContext } from '../../graphContext'
	import { openTrigger } from '$lib/components/flows/testing/flowTriggers'

	interface Props {
		data: {
			path: string
			isEditor: boolean
			newFlow: boolean
			extra_perms: Record<string, any>
			eventHandlers: GraphEventHandlers
			modules: FlowModule[]
			index: number
			disableAi: boolean
			simplifiableFlow: SimplifiableFlow
		}
	}

	let { data }: Props = $props()

	const { selectionManager } = getGraphContext()

	const { triggersCount, triggersState } = getContext<TriggerContext>('TriggerContext')

	function getScheduleCfg(primary: Trigger | undefined, triggersCount: TriggersCount | undefined) {
		return primary?.draftConfig
			? {
					enabled: primary?.draftConfig?.enabled,
					schedule: primary?.draftConfig?.schedule
				}
			: primary?.lightConfig
				? { enabled: primary?.lightConfig?.enabled, schedule: primary?.lightConfig?.schedule }
				: {
						enabled: !!triggersCount?.primary_schedule,
						schedule: triggersCount?.primary_schedule?.schedule
					}
	}

	let colorClasses = $derived(
		getNodeColorClasses('_VirtualItem', selectionManager?.isNodeSelected('Trigger'))
	)
</script>

<NodeWrapper>
	{#snippet children({ darkMode })}
		{#if data.simplifiableFlow?.simplifiedFlow != true}
			<FlowStartNode
				eventHandlers={data.eventHandlers}
				editMode={data.isEditor}
				newFlow={data.newFlow}
				disableAi={data.disableAi}
				showTriggers
			/>
		{:else}
			{@const primary = triggersState.triggers.find((t) => t.isPrimary)}
			<VirtualItemWrapper
				label="Check for new events"
				selectable={true}
				id={'Trigger'}
				on:select={() =>
					openTrigger(
						(id, options) => data?.eventHandlers?.select(id, options),
						{ triggersState },
						triggersState.triggers.findIndex((t) => t.isPrimary)
					)}
				{colorClasses}
			>
				{#if primary || $triggersCount?.primary_schedule}
					{@const { enabled, schedule } = getScheduleCfg(primary, $triggersCount)}
					{@const cadence = (primary && describeTriggerSchedule(primary)) || schedule}
					<div class="flex min-w-0 items-center gap-2 px-3 py-2 text-xs text-primary">
						<Calendar size={14} class="shrink-0 text-secondary" />
						<span class="truncate">
							{cadence || 'No schedule yet'}{enabled ? '' : ' (disabled)'}
						</span>
					</div>
				{:else}
					<Button
						variant="subtle"
						unifiedSize="sm"
						startIcon={{ icon: Calendar }}
						wrapperClasses="w-full"
						btnClasses="w-full justify-start font-normal"
						onClick={() => setScheduledPollSchedule(triggersState, triggersCount)}
					>
						Set a schedule
					</Button>
				{/if}
			</VirtualItemWrapper>
		{/if}
		{#if data.simplifiableFlow != undefined}
			<button
				class="absolute -top-[10px] -right-[10px] rounded-full h-[20px] w-[20px] trash center-center text-secondary
outline-[1px] outline dark:outline-gray-500 outline-gray-300 bg-surface duration-0 hover:bg-nord-950 hover:text-white"
				onclick={stopPropagation(
					preventDefault(() =>
						data?.eventHandlers?.simplifyFlow(!data.simplifiableFlow?.simplifiedFlow)
					)
				)}
				title={data.simplifiableFlow?.simplifiedFlow
					? 'Expand to full flow view'
					: 'Simplify flow view for scheduled poll'}
			>
				{#if data.simplifiableFlow?.simplifiedFlow}
					<Maximize2 size={12} strokeWidth={2} />
				{:else}
					<Minimize2 size={12} strokeWidth={2} />
				{/if}
			</button>
		{/if}
	{/snippet}
</NodeWrapper>
