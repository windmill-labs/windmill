<script lang="ts">
	import { createEventDispatcher } from 'svelte'
	import { Button } from '$lib/components/common'
	import Modal from '../modal/Modal.svelte'
	import {
		describeTriggerSchedule,
		getTriggerLabel,
		triggerDisplayNamesMap,
		triggerIconMapMono,
		type Trigger
	} from '$lib/components/triggers/utils'
	import { Bot } from 'lucide-svelte'
	import ToggleButtonGroup from '../toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '../toggleButton-v2/ToggleButton.svelte'
	import Badge from '../badge/Badge.svelte'
	import type { LinkedAgentDraft } from '$lib/components/flows/linkedAgentDrafts'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import type { InputSchema } from '$lib/components/runs/inputFields'
	import {
		hasScheduleTiming,
		scheduleTiming,
		scheduledInputs,
		scheduledRunAs
	} from './scheduleReview'

	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)

	interface Props {
		open?: boolean
		destination?: string
		draftTriggers?: Trigger[]
		flowSchema?: InputSchema
		flowRunAs?: string
		flowRunAsEmail?: string
		/** Saved agents this flow links to that have an unsaved draft. Scripts pass none: only a
		 *  flow step can link an agent. */
		draftAgents?: LinkedAgentDraft[]
		/** Whether this user may write each listed agent's resource, keyed by path. */
		agentCanWrite?: Record<string, boolean>
		/** Why an agent cannot be deployed, keyed by path, from the same rule the agent editor's own
		 *  Deploy button follows — so this dialog cannot offer a write that would be rejected. Decided
		 *  by the caller: this is a generic dialog the script editor mounts too, and agent validation
		 *  has no business in its bundle. */
		agentRefusal?: Record<string, string | undefined>
		isFlow?: boolean
	}

	let {
		open = $bindable(false),
		destination,
		draftTriggers = [],
		flowSchema,
		flowRunAs,
		flowRunAsEmail,
		draftAgents = [],
		agentCanWrite = {},
		agentRefusal = {},
		isFlow = false
	}: Props = $props()

	let selectedTriggers = $state.raw<Trigger[]>([])
	let selectedAgents: LinkedAgentDraft[] = $state([])

	const dispatch = createEventDispatcher<{
		canceled: void
		confirmed: { selectedTriggers: Trigger[]; selectedAgents: LinkedAgentDraft[] }
	}>()

	function toggleTrigger(trigger: Trigger, selected: 'discard' | 'deploy') {
		if (selected === 'discard') {
			selectedTriggers = selectedTriggers.filter((t) => t !== trigger)
		} else if (!selectedTriggers.includes(trigger)) {
			selectedTriggers = [...selectedTriggers, trigger]
		}
	}

	function toggleAgent(agent: LinkedAgentDraft, selected: 'discard' | 'deploy') {
		if (selected === 'discard') {
			selectedAgents = selectedAgents.filter((a) => a.path !== agent.path)
		} else if (!selectedAgents.some((a) => a.path === agent.path)) {
			selectedAgents = [...selectedAgents, agent]
		}
	}

	function checkSavePermissions(trigger: Trigger) {
		// Creating http trigger is forbidden for non-admin users
		const adminOnly =
			trigger.type === 'http' &&
			!actingUser?.is_admin &&
			!actingUser?.is_super_admin &&
			trigger.isDraft

		const invalidConfig =
			!trigger.draftConfig?.canSave ||
			(isFlow && trigger.type === 'schedule' && !hasScheduleTiming(trigger))

		return invalidConfig ? 'invalid-config' : adminOnly ? 'admin-only' : 'deploy'
	}

	function checkAgentPermissions(agent: LinkedAgentDraft): {
		state: 'deploy' | 'read-only' | 'invalid-config'
		reason?: string
	} {
		if (agentCanWrite[agent.path] === false) {
			return { state: 'read-only' }
		}
		const refusal = agentRefusal[agent.path]
		return refusal ? { state: 'invalid-config', reason: refusal } : { state: 'deploy' }
	}

	$effect(() => {
		if (!open) return
		selectedTriggers = [...draftTriggers].filter((t) => checkSavePermissions(t) === 'deploy')
		selectedAgents = [...draftAgents].filter((a) => checkAgentPermissions(a).state === 'deploy')
	})

	const runnable = $derived(isFlow ? 'flow' : 'script')
	const discarded = $derived(draftTriggers.length - selectedTriggers.length)
	const hasSchedules = $derived(isFlow && draftTriggers.some((t) => t.type === 'schedule'))
</script>

{#snippet choice(
	name: string,
	selected: boolean,
	no: string,
	yes: string,
	toggle: (value: 'discard' | 'deploy') => void
)}
	<ToggleButtonGroup
		ariaLabel={name}
		class="w-fit"
		selected={selected ? 'deploy' : 'discard'}
		onSelected={toggle}
	>
		{#snippet children({ item })}
			<ToggleButton label={no} value="discard" {item} size="sm" />
			<ToggleButton label={yes} value="deploy" {item} size="sm" />
		{/snippet}
	</ToggleButtonGroup>
{/snippet}

<Modal
	title="Review before deploying"
	manageFocus
	class="w-full sm:max-w-xl"
	fitHeight
	enterConfirms={false}
	bind:open={
		() => open,
		(shown) => {
			if (!shown && open) dispatch('canceled')
		}
	}
>
	<div class="flex flex-col gap-5">
		{#if destination}
			<p class="text-xs text-secondary break-all">{isFlow ? 'Flow' : 'Script'} · {destination}</p>
		{/if}
		{#if draftTriggers.length}
			<section class="flex flex-col gap-1">
				<h3 class="text-sm font-semibold">Triggers</h3>
				<p class="text-xs text-secondary" role="status">
					{#if hasSchedules && draftTriggers.some((t) => t.isDraft)}
						{#if selectedTriggers.some((t) => t.isDraft)}
							Deploying the flow enables the selected new triggers.
						{:else}
							No new triggers will be enabled.
						{/if}
					{:else if hasSchedules && !selectedTriggers.length}
						No trigger changes will be deployed.
					{:else if draftTriggers.some((t) => t.isDraft)}
						New triggers start automatically when you deploy the {runnable}.
					{:else}
						Choose which trigger changes to deploy with the {runnable}.
					{/if}
				</p>
				{#each draftTriggers as trigger (trigger)}
					{@const Icon = triggerIconMapMono[trigger.type]}
					{@const permission = checkSavePermissions(trigger)}
					{@const selected = selectedTriggers.includes(trigger)}
					{@const flowSchedule = isFlow && trigger.type === 'schedule'}
					{@const cfg = trigger.draftConfig}
					{@const label =
						flowSchedule && !/^[\p{L}\d _()-]{1,60}$/u.test(cfg?.summary ?? '')
							? 'Schedule'
							: getTriggerLabel(trigger) || triggerDisplayNamesMap[trigger.type]}
					<div class="flex flex-wrap items-center justify-between gap-2 py-2">
						<div class="flex min-w-0 flex-1 basis-52 gap-2">
							<Icon size={15} class="mt-0.5 shrink-0 text-secondary" />
							<div class="min-w-0 flex flex-col gap-0.5 text-xs">
								<span
									class={['break-all font-medium', { 'text-secondary line-through': !selected }]}
									>{label}</span
								>
								{#if flowSchedule}
									{@const timing = scheduleTiming(trigger)}
									{@const account = scheduledRunAs(
										trigger,
										actingUser,
										destination,
										flowRunAs,
										flowRunAsEmail
									)}
									<span class="text-secondary break-words"
										>{timing?.cadence ?? 'Check the schedule and time zone'}</span
									>
									{#if permission !== 'deploy'}
										<span>Cancel to finish setting up this schedule.</span>
									{:else}
										<span class="break-words">{scheduledInputs(cfg?.args ?? {}, flowSchema)}</span>
										{#if account && selected}
											<span class="text-secondary break-words">{account}</span>
										{/if}
										{#if selected && !trigger.isDraft && cfg?.enabled === false}
											<span>Stays disabled after the update.</span>
										{:else if selected && timing?.pausedUntil}
											<span>Paused until {timing.pausedUntil}</span>
										{/if}
									{/if}
								{:else if trigger.type === 'schedule'}
									<span class="text-secondary break-words"
										>{describeTriggerSchedule(trigger) ??
											[trigger.draftConfig?.schedule, trigger.draftConfig?.timezone]
												.filter(Boolean)
												.join(' ')}</span
									>
									{#if trigger.draftConfig?.paused_until}
										<span class="text-secondary"
											>Paused until {trigger.draftConfig.paused_until}</span
										>
									{/if}
								{:else if label !== triggerDisplayNamesMap[trigger.type]}
									<span class="text-secondary">{triggerDisplayNamesMap[trigger.type]}</span>
								{/if}
							</div>
						</div>
						{#if permission === 'deploy'}
							{@render choice(
								label,
								selected,
								trigger.isDraft ? 'Discard' : 'Reset',
								trigger.isDraft ? 'Enable' : 'Update',
								(value) => toggleTrigger(trigger, value)
							)}
						{:else}
							<Badge color="red"
								>{permission === 'admin-only'
									? 'Admin only'
									: flowSchedule
										? 'Incomplete'
										: 'Invalid config'}</Badge
							>
						{/if}
					</div>
				{/each}
				{#if discarded}
					<p class="text-xs text-red-600 dark:text-red-400" role="status">
						Deploying will permanently discard {discarded === 1
							? 'one trigger draft'
							: `${discarded} trigger drafts`}. Existing triggers stay in place.
					</p>
				{/if}
			</section>
		{/if}
		{#if draftAgents.length}
			<section class="flex flex-col gap-1">
				<h3 class="text-sm font-semibold">Agents</h3>
				<p class="text-xs text-secondary"> Keep a draft to use the version already deployed. </p>
				{#each draftAgents as agent (agent.path)}
					{@const permission = checkAgentPermissions(agent)}
					{@const selected = selectedAgents.some((a) => a.path === agent.path)}
					<div class="flex flex-wrap items-center justify-between gap-2 py-2">
						<div class="flex min-w-0 flex-1 basis-52 gap-2">
							<Bot size={15} class="mt-0.5 shrink-0 text-secondary" />
							<div class="min-w-0 flex flex-col items-start gap-1 text-xs">
								<span class="break-all font-medium">{agent.path}</span>
								{#if agent.noDeployed && !selected}
									<span class="text-red-600 dark:text-red-400"
										>This flow cannot run until you deploy this agent for the first time.</span
									>
								{:else if agent.noDeployed}
									<Badge small color="indigo">Never deployed</Badge>
								{/if}
							</div>
						</div>
						{#if permission.state === 'deploy'}
							{@render choice(
								agent.path,
								selected,
								'Keep as draft',
								agent.noDeployed ? 'Deploy' : 'Update',
								(value) => toggleAgent(agent, value)
							)}
						{:else if permission.state === 'read-only'}
							<Badge color="red" title="You do not have write access to this agent">Read-only</Badge
							>
						{:else}
							<Badge color="red" title={permission.reason}>Invalid config</Badge>
						{/if}
					</div>
				{/each}
			</section>
		{/if}
	</div>
	{#snippet actions()}
		<Button
			unifiedSize="sm"
			variant="accent"
			onClick={() => dispatch('confirmed', { selectedTriggers, selectedAgents })}
		>
			Deploy {runnable}
		</Button>
	{/snippet}
</Modal>
