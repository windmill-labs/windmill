<script lang="ts">
	import FlowCard from '../flows/common/FlowCard.svelte'
	import { getContext, onDestroy, createEventDispatcher } from 'svelte'
	import type { TriggerContext } from '$lib/components/triggers'
	import TriggersTable from './TriggersTable.svelte'
	import CaptureWrapper from './CaptureWrapper.svelte'
	import { fade } from 'svelte/transition'
	import { ChevronRight } from 'lucide-svelte'
	import Button from '../common/button/Button.svelte'
	import TriggersWrapperV2 from './TriggersWrapper.svelte'
	import {
		standaloneTriggerDraftKind,
		triggerIconMapMono,
		triggerKindLabels,
		triggerTypeToCaptureKind,
		type TriggerType,
		CLOUD_DISABLED_TRIGGER_TYPES,
		type Trigger
	} from './utils'
	import { isCloudHosted } from '$lib/cloud'
	import {
		ScheduleService,
		WebsocketTriggerService,
		PostgresTriggerService,
		KafkaTriggerService,
		NatsTriggerService,
		MqttTriggerService,
		AmqpTriggerService,
		HttpTriggerService,
		GcpTriggerService,
		AzureTriggerService,
		SqsTriggerService,
		EmailTriggerService,
		NativeTriggerService,
		type NativeServiceName
	} from '$lib/gen'
	import { sendUserToast } from '$lib/toast'
	import { UserDraft } from '$lib/userDraft.svelte'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import Alert from '../common/alert/Alert.svelte'
	import type { FlowEditorContext } from '../flows/types'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { FLOW_OVERVIEW_ID } from '../graph/selectionUtils.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		noEditor: boolean
		newItem?: boolean
		currentPath: string
		fakeInitialPath?: string
		runnableVersion?: string | undefined
		args?: Record<string, any>
		initialPath: string
		isFlow: boolean
		canHavePreprocessor?: boolean
		hasPreprocessor?: boolean
		isDeployed?: boolean
		schema?: Record<string, any> | undefined
		noCapture?: boolean
		isEditor?: boolean
		onDeployTrigger?: (trigger: Trigger) => void
		/** A flow in chat mode: its webhook examples then name a conversation. */
		chatMode?: boolean
		/**
		 * Only the open trigger, for a flow whose Flow details lists its triggers: the panel's way
		 * back leads there, and closing the trigger goes back there too.
		 */
		noList?: boolean
	}

	let {
		noEditor,
		newItem = false,
		currentPath,
		fakeInitialPath = '',
		runnableVersion = undefined,
		args = {},
		initialPath,
		isFlow,
		canHavePreprocessor = false,
		hasPreprocessor = false,
		isDeployed = false,
		schema = undefined,
		noCapture = false,
		isEditor = true,
		onDeployTrigger,
		chatMode = false,
		noList = false
	}: Props = $props()

	let config: Record<string, any> = $state({})
	let width = $state(0)
	let emailDomain: string | null | undefined = $state(undefined)
	let isValid = $state(false)
	let renderCount = $state(0)
	let loading = $state(false)

	// Wide enough to keep the list beside the open trigger; narrower, one replaces the other.
	const wide = $derived(width >= 1000)
	const { triggersState, triggersCount } = getContext<TriggerContext>('TriggerContext')

	const flowEditorContext = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const chatInputEnabled = $derived(
		Boolean(flowEditorContext?.flowStore?.val?.value?.chat_input_enabled)
	)

	const dispatch = createEventDispatcher()
	onDestroy(() => {
		dispatch('exitTriggers')
	})

	// Handle trigger selection
	function onSelect(triggerIndex: number) {
		triggersState.selectedTriggerIndex = triggerIndex
	}

	let deletingTrigger = $state<number | undefined>(undefined)
	async function deleteDeployedTrigger(triggerIndex: number) {
		const { type: triggerType, path: triggerPath } = triggersState.triggers[triggerIndex]
		if (!triggerPath) {
			return
		}

		const deleteHandlers = {
			schedule: () => ScheduleService.deleteSchedule,
			websocket: () => WebsocketTriggerService.deleteWebsocketTrigger,
			postgres: () => PostgresTriggerService.deletePostgresTrigger,
			kafka: () => KafkaTriggerService.deleteKafkaTrigger,
			nats: () => NatsTriggerService.deleteNatsTrigger,
			gcp: () => GcpTriggerService.deleteGcpTrigger,
			azure: () => AzureTriggerService.deleteAzureTrigger,
			sqs: () => SqsTriggerService.deleteSqsTrigger,
			mqtt: () => MqttTriggerService.deleteMqttTrigger,
			amqp: () => AmqpTriggerService.deleteAmqpTrigger,
			http: () => HttpTriggerService.deleteHttpTrigger,
			email: () => EmailTriggerService.deleteEmailTrigger
		}

		const nativeTriggerServices: Record<string, NativeServiceName> = {
			nextcloud: 'nextcloud',
			google: 'google',
			github: 'github'
		}

		const deleteHandler = deleteHandlers[triggerType as keyof typeof deleteHandlers]
		const nativeServiceName = nativeTriggerServices[triggerType]

		if (deletingTrigger === triggerIndex) return

		deletingTrigger = triggerIndex
		try {
			if (nativeServiceName) {
				await NativeTriggerService.deleteNativeTrigger({
					workspace: $operatingWorkspace ?? '',
					serviceName: nativeServiceName,
					externalId: triggerPath ?? ''
				})
			} else if (deleteHandler) {
				await deleteHandler()({
					workspace: $operatingWorkspace ?? '',
					path: triggerPath ?? ''
				})
			} else {
				return
			}
			sendUserToast(`Successfully deleted ${triggerType} trigger: ${triggerPath}`)
		} catch (error) {
			sendUserToast(error.body || error.message, true)
		} finally {
			deletingTrigger = undefined
		}
	}

	async function deleteTrigger(triggerIndex: number | undefined) {
		if (triggerIndex === undefined) {
			return
		}
		// If the trigger is deployed, delete the trigger from the db
		if (
			!triggersState.triggers[triggerIndex].isDraft &&
			triggersState.triggers[triggerIndex].path
		) {
			await deleteDeployedTrigger(triggerIndex)
		}

		triggersState.deleteTrigger(triggersCount, triggerIndex)
		if (noList) backToFlowDetails()
	}

	function backToFlowDetails() {
		flowEditorContext?.selectionManager.selectId(FLOW_OVERVIEW_ID, { openPanel: true })
	}

	async function handleUpdate(trigger: number | undefined, path: string) {
		if (trigger === undefined || trigger === -1) {
			return
		}

		const { type: triggerType, id: triggerId, path: triggerPath } = triggersState.triggers[trigger]
		loading = true

		triggersState.selectedTriggerIndex = undefined
		triggersState.deleteTrigger(triggersCount, trigger)

		if (triggerType === 'schedule') {
			await triggersState.fetchSchedules(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'websocket') {
			await triggersState.fetchWebsocketTriggers(
				triggersCount,
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'postgres') {
			await triggersState.fetchPostgresTriggers(
				triggersCount,
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'kafka') {
			await triggersState.fetchKafkaTriggers(
				triggersCount,
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'nats') {
			await triggersState.fetchNatsTriggers(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'gcp') {
			await triggersState.fetchGcpTriggers(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'azure') {
			await triggersState.fetchAzureTriggers(
				triggersCount,
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'sqs') {
			await triggersState.fetchSqsTriggers(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'mqtt') {
			await triggersState.fetchMqttTriggers(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'amqp') {
			await triggersState.fetchAmqpTriggers(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'http') {
			await triggersState.fetchHttpTriggers(triggersCount, $operatingWorkspace, currentPath, isFlow)
		} else if (triggerType === 'email') {
			await triggersState.fetchEmailTriggers(
				triggersCount,
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'nextcloud') {
			await triggersState.fetchNativeTriggers(
				triggersCount,
				'nextcloud',
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'google') {
			await triggersState.fetchNativeTriggers(
				triggersCount,
				'google',
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		} else if (triggerType === 'github') {
			await triggersState.fetchNativeTriggers(
				triggersCount,
				'github',
				$operatingWorkspace,
				currentPath,
				isFlow
			)
		}

		triggersState.selectedTriggerIndex = triggersState.triggers.findIndex(
			(t) => t.path === path && t.type === triggerType
		)
		loading = false
		if (noList && triggersState.selectedTriggerIndex === -1) backToFlowDetails()

		onDeployTrigger?.({ type: triggerType, id: triggerId, path: triggerPath })
	}

	function handleUpdateDraftConfig(
		triggerIndex: number | undefined,
		newConfig: Record<string, any>,
		saveDisabled: boolean
	) {
		if (triggerIndex !== undefined && triggerIndex !== -1 && newConfig) {
			triggersState.setDraftConfig(triggerIndex, { ...newConfig, canSave: !saveDisabled })
		}
	}

	async function handleResetDraft(index: number | undefined) {
		if (index === undefined) return
		const trigger = triggersState.triggers[index]
		const itemKind = standaloneTriggerDraftKind(trigger)
		const workspace = $operatingWorkspace
		if (itemKind && workspace && trigger.path) {
			const query = { workspace, itemKind, path: trigger.path }
			UserDraft.clear(itemKind, trigger.path, { workspace })
			await UserDraftDbSyncer.flush(query)
			if (
				UserDraftDbSyncer.getConflict(query).conflict ||
				UserDraftDbSyncer.getState(query).failureMessage
			) {
				sendUserToast('Could not discard the trigger draft. Try again.', true)
				return
			}
			if (triggersState.triggers[index] !== trigger) return
		}
		triggersState.setDraftConfig(index, undefined)
		renderCount++
	}

	function handleAddTrigger(type: TriggerType) {
		const newTrigger = triggersState.addDraftTrigger(
			triggersCount,
			type,
			type === 'schedule' ? initialPath : undefined
		)
		triggersState.selectedTriggerIndex = newTrigger
	}

	const cloudDisabled = $derived(
		CLOUD_DISABLED_TRIGGER_TYPES.includes(triggersState.selectedTrigger?.type ?? '') &&
			isCloudHosted()
	)

	const selected = $derived(triggersState.selectedTrigger)
	const showList = $derived(!noList && (wide || !selected))
	const showCrumbs = $derived(!noList && !!selected && !wide)
	const captureKind = $derived.by(() => {
		if (!selected || noCapture || cloudDisabled) return undefined
		if (selected.type === 'schedule' || selected.type === 'poll') return undefined
		return triggerTypeToCaptureKind(selected.type)
	})
	const runnable = $derived(isFlow ? 'flow' : 'script')
	const help = 'https://www.windmill.dev/docs/getting_started/triggers'
	const subtitle = $derived(
		`Triggers start this ${runnable} automatically${isDeployed ? '' : ' once it is deployed'}. Webhook and email are built in.`
	)
</script>

{#snippet crumbs()}
	<nav aria-label="Triggers" class="mr-auto flex min-w-0 items-center gap-1">
		<Button
			variant="subtle"
			unifiedSize="sm"
			title="Back to all triggers"
			onClick={() => (triggersState.selectedTriggerIndex = undefined)}
		>
			Triggers
		</Button>
		<ChevronRight size={16} class="shrink-0 text-secondary" />
		<span class="truncate text-sm font-semibold text-emphasis">
			{selected ? triggerKindLabels[selected.type] : ''}
		</span>
	</nav>
{/snippet}

<div bind:clientWidth={width} class="h-full w-full">
	{#if chatInputEnabled}
		<div class="p-2 pb-0">
			<Alert type="warning" title="Chat Input Mode Enabled" size="xs">
				This flow will only accept
				<span class="font-mono text-xs bg-surface-secondary px-1 rounded"> user_message</span>
				as input parameter.
			</Alert>
		</div>
	{/if}
	<FlowCard
		{noEditor}
		title={showCrumbs || (noList && selected) ? undefined : 'Triggers'}
		subtitle={selected ? undefined : subtitle}
		subtitleDocLink={help}
	>
		{#snippet header()}
			{#if noList && selected}
				{@const Icon = triggerIconMapMono[selected.type]}
				<div class="mr-auto flex min-w-0 items-center gap-2 pr-2">
					<Icon size={16} class="shrink-0 text-secondary" />
					<span class="truncate text-sm font-semibold text-emphasis">
						{triggerKindLabels[selected.type]}
					</span>
				</div>
			{:else if showCrumbs}
				{@render crumbs()}
			{/if}
		{/snippet}
		<div class="flex h-full">
			{#if showList}
				<div
					class={['min-w-0 overflow-auto p-2', selected ? 'w-[350px] shrink-0 border-r' : 'grow']}
				>
					{#if noEditor && !selected}
						<p class="px-2 py-1 text-xs text-secondary">
							{subtitle}
							<a href={help} target="_blank" rel="noreferrer" class="text-accent hover:underline"
								>Docs</a
							>
						</p>
					{/if}
					<TriggersTable
						selectedTrigger={triggersState.selectedTriggerIndex}
						{onSelect}
						triggers={triggersState.triggers}
						isEditor={isEditor && isFlow}
						onAddDraftTrigger={handleAddTrigger}
						onDeleteDraft={deleteTrigger}
						onReset={handleResetDraft}
						webhookToken={$triggersCount?.webhook_count}
						emailToken={$triggersCount?.default_email_count}
					/>
				</div>
			{/if}

			{#if selected || (noList && loading)}
				<div class="min-w-0 grow overflow-auto px-4 pt-2 pb-8" style="scrollbar-gutter: stable">
					{#if noEditor && showCrumbs}
						<div class="flex pb-2">{@render crumbs()}</div>
					{/if}
					{#if loading}
						<div
							class="animate-skeleton dark:bg-frost-900/50 [animation-delay:1000ms] h-full w-full"
						></div>
					{:else if selected}
						{#key [renderCount, triggersState.selectedTriggerIndex].join('-')}
							<div
								class="flex flex-col gap-8"
								in:fade={{ duration: 100, delay: 100 }}
								out:fade={{ duration: 100 }}
							>
								<div>
									{#if isEditor && selected.type !== 'schedule' && selected.draftConfig && standaloneTriggerDraftKind(selected)}
										<p class="text-xs text-secondary py-2">
											These changes stay in draft until you choose Update. Deploying the {runnable}
											does not apply them.
										</p>
									{/if}
									<TriggersWrapperV2
										selectedTrigger={selected}
										{isFlow}
										{initialPath}
										{fakeInitialPath}
										{currentPath}
										{runnableVersion}
										{isDeployed}
										small={!wide}
										{args}
										{newItem}
										{schema}
										{isEditor}
										{chatMode}
										onDelete={() => {
											deleteTrigger(triggersState.selectedTriggerIndex)
										}}
										onUpdate={(path) => {
											handleUpdate(triggersState.selectedTriggerIndex, path)
										}}
										onConfigChange={(cfg, canSave, updated) => {
											if (updated) {
												handleUpdateDraftConfig(triggersState.selectedTriggerIndex, cfg, canSave)
											} else if (
												triggersState.selectedTriggerIndex !== undefined &&
												!triggersState.selectedTrigger?.isDraft &&
												triggersState.selectedTrigger?.draftConfig
											) {
												triggersState.setDraftConfig(triggersState.selectedTriggerIndex, undefined)
											}
										}}
										onCaptureConfigChange={(cfg, isValidConfig) => {
											config = cfg
											isValid = isValidConfig
										}}
										onReset={() => {
											handleResetDraft(triggersState.selectedTriggerIndex)
										}}
										onEmailDomain={(domain) => {
											emailDomain = domain
										}}
									/>
								</div>
								{#if captureKind}
									<CaptureWrapper
										path={initialPath || fakeInitialPath}
										{isFlow}
										captureType={captureKind}
										{hasPreprocessor}
										{canHavePreprocessor}
										args={config}
										data={{ args, hash: !isFlow ? runnableVersion : undefined, emailDomain }}
										{isValid}
										triggerDeployed={!selected.isDraft}
										on:applyArgs
										on:updateSchema
										on:addPreprocessor
									/>
								{/if}
							</div>
						{/key}
					{/if}
				</div>
			{:else if noList}
				<p class="px-4 py-2 text-xs text-secondary">Flow details lists this flow's triggers.</p>
			{/if}
		</div>
	</FlowCard>
</div>
