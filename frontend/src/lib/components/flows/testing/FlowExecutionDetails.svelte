<script lang="ts">
	import { getContext } from 'svelte'
	import {
		Calendar,
		ChevronRight,
		Ellipsis,
		GitCompareArrows,
		History,
		MessageSquare,
		Plus,
		UserRound,
		Zap
	} from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import type { TriggerContext } from '$lib/components/triggers'
	import AddTriggersButton from '$lib/components/triggers/AddTriggersButton.svelte'
	import TriggerLabel from '$lib/components/triggers/TriggerLabel.svelte'
	import {
		describeTrigger,
		triggerIconMapMono,
		triggerKindLabels,
		type TriggerType
	} from '$lib/components/triggers/utils'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { flowDeploymentChanges } from '../flowDeploymentDiff'
	import type { FlowEditorContext } from '../types'
	import { flowRunAs } from './flowRunAs'
	import { openTrigger } from './flowTriggers'

	const { flowStore, pathStore, overview, selectionManager, customUi, detailPage } =
		getContext<FlowEditorContext>('FlowEditorContext')
	const { triggersState, triggersCount } = getContext<TriggerContext>('TriggerContext')
	const user = useOperatingUser()
	const role = useRoleCapabilities()
	// Past this many, the rest unfold here: the triggers panel shows one trigger, not a list.
	const SHOWN_TRIGGERS = 5
	let allTriggers = $state(false)
	const shownTriggers = $derived(
		allTriggers ? triggersState.triggers : triggersState.triggers.slice(0, SHOWN_TRIGGERS)
	)
	const identity = $derived(
		customUi.settingsPanel !== false && $role.run && user.current
			? flowRunAs(user.current, flowStore.val, overview?.deployedFlow())
			: undefined
	)
	const pending = $derived(
		overview?.deployed()
			? flowDeploymentChanges(overview.deployedFlow(), {
					...flowStore.val,
					path: $pathStore,
					draft_triggers: triggersState.getDraftTriggersSnapshot()
				})
			: ''
	)
	const deployment = $derived.by(() => {
		if (!overview?.deployed()) return 'Draft only'
		const version = overview.version()
		if (version == null) return pending ? 'Draft changes' : 'Deployed'
		const base = overview.draftBase()
		if (base != null && base !== String(version)) return `Draft from ${base} · version ${version}`
		if (identity?.change) return `v${version}`
		return pending ? `Draft changes · v${version}` : `Version ${version}`
	})

	function open(index: number) {
		openTrigger((id, options) => selectionManager.selectId(id, options), { triggersState }, index)
	}

	function addTrigger(type: TriggerType) {
		open(triggersState.addDraftTrigger(triggersCount, type))
	}
</script>

{#snippet triggerList()}
	<!-- Each trigger is its own row, so opening one takes one click from here. -->
	<div class="flex min-w-0 items-start gap-2 px-1 text-xs">
		<div class="flex h-7 shrink-0 items-center gap-2">
			<Zap size={14} class="shrink-0 text-secondary" />
			<span class="w-20 text-secondary">Triggers</span>
		</div>
		<ul class="flex min-w-0 grow flex-col" aria-label="Triggers">
			{#if flowStore.val.value.chat_input_enabled}
				<li>
					<Button
						variant="subtle"
						unifiedSize="sm"
						wrapperClasses="w-full"
						btnClasses="w-full min-w-0 justify-start px-1 h-7 font-normal"
						startIcon={{ icon: MessageSquare, classes: 'text-secondary' }}
						endIcon={{ icon: ChevronRight, classes: 'text-secondary' }}
						title="Open the chat"
						onClick={() => selectionManager.selectId('Input', { openPanel: true })}
					>
						<span class="grow text-left text-primary">Chat</span>
					</Button>
				</li>
			{/if}
			{#each shownTriggers as trigger, index (trigger)}
				{@const description = describeTrigger(trigger)}
				<li>
					<Button
						variant="subtle"
						unifiedSize="sm"
						wrapperClasses="w-full"
						btnClasses="w-full min-w-0 justify-start px-1 h-7 font-normal"
						startIcon={{ icon: triggerIconMapMono[trigger.type], classes: 'text-secondary' }}
						endIcon={{ icon: ChevronRight, classes: 'text-secondary' }}
						title={[triggerKindLabels[trigger.type], description].filter(Boolean).join(' · ')}
						onClick={() => open(index)}
					>
						<span class="flex min-w-0 grow items-center gap-1 text-left text-primary">
							<!-- The kind stays whole; the description gives way. -->
							<span class="flex shrink-0 items-center gap-1">
								<TriggerLabel {trigger} label={triggerKindLabels[trigger.type]} />
							</span>
							{#if description}
								<span class="min-w-0 truncate text-secondary">{description}</span>
							{/if}
						</span>
					</Button>
				</li>
			{/each}
			{#if !allTriggers && triggersState.triggers.length > SHOWN_TRIGGERS}
				<li>
					<Button
						variant="subtle"
						unifiedSize="sm"
						wrapperClasses="w-full"
						btnClasses="w-full justify-start px-1 h-7 font-normal text-secondary"
						startIcon={{ icon: Ellipsis }}
						onClick={() => (allTriggers = true)}
					>
						Show {triggersState.triggers.length - SHOWN_TRIGGERS} more
					</Button>
				</li>
			{/if}
			<li>
				<AddTriggersButton
					isEditor={!detailPage}
					placement="bottom-start"
					onAddDraftTrigger={addTrigger}
				>
					<Button
						variant="subtle"
						unifiedSize="sm"
						nonCaptureEvent
						btnClasses="px-1 h-7 font-normal text-secondary"
						startIcon={{ icon: Plus }}
					>
						Add trigger
					</Button>
				</AddTriggersButton>
			</li>
		</ul>
	</div>
{/snippet}

{#snippet detail(
	icon: typeof Zap,
	label: string,
	value: string,
	hint: string,
	action?: () => void,
	link?: string,
	other?: [label: string, value: string]
)}
	{@const title = [`${label} ${value}`, other?.join(' '), hint].filter(Boolean).join(' · ')}
	{#snippet contents()}
		<span class="w-20 shrink-0 text-left font-normal text-secondary">{label}</span>
		<span class={['min-w-6 truncate text-left text-primary', { grow: !other }]}>{value}</span>
		{#if other}
			<span class="shrink-0 font-normal text-secondary">·&nbsp; {other[0]}</span>
			<span class="min-w-0 grow truncate text-left text-primary">{other[1]}</span>
		{/if}
	{/snippet}
	{#if action}
		<Button
			variant="subtle"
			unifiedSize="sm"
			btnClasses="w-full min-w-0 px-1 h-auto min-h-7 py-1"
			startIcon={{ icon, classes: 'text-secondary' }}
			endIcon={{ icon: ChevronRight, classes: 'text-secondary' }}
			{title}
			onClick={action}
		>
			{@render contents()}
			{#if link}<span class="text-secondary">{link}</span>{/if}
		</Button>
	{:else}
		{@const Icon = icon}
		<div class="flex h-7 min-w-0 items-center gap-2 px-1 text-xs" {title}>
			<Icon size={14} class="shrink-0 text-secondary" />
			{@render contents()}
		</div>
	{/if}
{/snippet}

{#if overview && detailPage}
	{@const deployed = overview.deployedFlow()}
	{@const runOptions = overview.runOptions?.summary()}
	{@const runAsHint =
		'Without a fixed flow account, direct runs use the caller’s permissions, webhooks use the token owner’s, and other triggers can use their own account.'}
	<div class="flex min-w-0 flex-col">
		<!-- As the page's Triggers tab was: a role without code gets no triggers to set up. -->
		{#if $role.code}
			{@render triggerList()}
		{/if}
		{#if identity}
			{@render detail(UserRound, 'Runs as', identity.live ?? 'Unknown', runAsHint)}
		{/if}
		<Button
			variant="subtle"
			unifiedSize="sm"
			btnClasses="w-full min-w-0 px-1 h-auto min-h-7 py-1 font-normal"
			startIcon={{ icon: History, classes: 'text-secondary' }}
			endIcon={{ icon: ChevronRight, classes: 'text-secondary' }}
			title="See the earlier versions of this flow"
			onClick={overview.compare}
		>
			<span class="w-20 shrink-0 text-left text-secondary">Version</span>
			<span class="min-w-0 grow truncate text-left text-primary">
				{overview.version() ?? 'Deployed'}
				{#if deployed?.edited_at}
					<span class="text-secondary">
						· Edited <TimeAgo date={deployed.edited_at} noSeconds /> by {deployed.edited_by}
					</span>
				{/if}
			</span>
			<span class="text-secondary">History</span>
		</Button>
		{#if runOptions}
			{@render detail(
				Calendar,
				'Run options',
				runOptions,
				'Used by the runs started from this page until changed. A date is for the next run only.',
				overview.runOptions?.edit,
				'Change'
			)}
		{/if}
	</div>
{:else if overview}
	<div class="flex min-w-0 flex-col">
		{#if customUi.triggers !== false}
			{@render triggerList()}
		{/if}
		{#if identity}
			{@render detail(
				UserRound,
				'Tests run as',
				identity.test,
				'View permissions. Without a fixed flow account, direct runs use the caller’s permissions, webhooks use the token owner’s, and other triggers can use their own account.',
				() => selectionManager.selectId('settings-permissions', { openPanel: true }),
				undefined,
				overview.deployed() ? ['Live runs as', identity.live ?? 'Unknown'] : undefined
			)}
		{/if}
		{@render detail(
			GitCompareArrows,
			'Deployment',
			deployment,
			[
				pending,
				overview.deployed()
					? 'Compare this draft with the current deployment.'
					: 'This flow has never been deployed.'
			]
				.filter(Boolean)
				.join(' · '),
			overview.canCompare() ? overview.compare : undefined,
			'Compare',
			identity?.change ? ['If deployed', identity.change] : undefined
		)}
	</div>
{/if}
