<script lang="ts">
	import { NativeTriggerService } from '$lib/gen/services.gen'
	import type { NativeServiceName, TriggerMode } from '$lib/gen/types.gen'
	import type { ExtendedNativeTrigger } from './utils'
	import { getServiceConfig } from './utils'
	import { sendUserToast } from '$lib/utils'
	import { useEditRights, useTriggerLock } from '$lib/operatorWriteRights'
	import TriggerModeToggle from '$lib/components/triggers/TriggerModeToggle.svelte'
	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import RowIcon from '$lib/components/common/table/RowIcon.svelte'
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import { Eye, List, Pen, RefreshCw, Trash } from 'lucide-svelte'
	import { MediaQuery } from 'svelte/reactivity'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { isNewTabClick } from '$lib/navigation'
	import Alert from '$lib/components/common/alert/Alert.svelte'
	import GoogleDriveIcon from '$lib/components/icons/GoogleDriveIcon.svelte'
	import GoogleCalendarIcon from '$lib/components/icons/GoogleCalendarIcon.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	const triggerLock = useTriggerLock()
	const editRights = useEditRights()

	const operatingWorkspace = useOperatingWorkspace()

	type TriggerW = ExtendedNativeTrigger & { marked?: any }

	interface Props {
		service: NativeServiceName
		triggers: TriggerW[]
		loading?: boolean
		onEdit?: (trigger: TriggerW) => void
		onRecreate?: (trigger: TriggerW) => void
		onSync?: () => Promise<void>
		onUpdate?: () => void
	}

	let { service, triggers = [], loading = false, onEdit, onRecreate, onUpdate }: Props = $props()

	const serviceConfig = $derived(getServiceConfig(service))
	// The row's buttons show from md up; their menu entries are there for narrower screens.
	const wide = new MediaQuery('min-width: 768px')
	// A native trigger's runs record its external id as their trigger. The runnable's path is
	// what lets the runs query use an index: `trigger` has none. The cost: runs made before the
	// trigger was pointed at its current script or flow are not listed.
	const runsHref = (externalId: string, runnablePath: string) =>
		`/runs?trigger_path=${encodeURIComponent(externalId)}&job_trigger_kind=${service}&path=${encodeURIComponent(runnablePath)}`
	let deleteConfirmationOpen = $state(false)
	let triggerToDelete = $state<ExtendedNativeTrigger | null>(null)
	let isDeleting = $state(false)

	function openDeleteConfirmation(trigger: ExtendedNativeTrigger) {
		triggerToDelete = trigger
		deleteConfirmationOpen = true
	}

	function closeDeleteConfirmation() {
		deleteConfirmationOpen = false
		triggerToDelete = null
		isDeleting = false
	}

	async function onToggleMode(trigger: TriggerW, mode: TriggerMode): Promise<boolean> {
		const enabled = mode === 'enabled'
		try {
			await NativeTriggerService.setNativeTriggerEnabled({
				workspace: $operatingWorkspace!,
				serviceName: service,
				externalId: trigger.external_id,
				requestBody: { enabled }
			})
		} catch (err: any) {
			sendUserToast(
				`Failed to ${enabled ? 'enable' : 'disable'} trigger: ${err.body ?? err.message}`,
				true
			)
			return false
		}
		sendUserToast(
			`${enabled ? 'Enabled' : 'Disabled'} ${serviceConfig?.serviceDisplayName} trigger ${trigger.external_id}`
		)
		onUpdate?.()
		return true
	}

	async function confirmDeleteTrigger() {
		if (!triggerToDelete) return

		isDeleting = true
		try {
			await NativeTriggerService.deleteNativeTrigger({
				workspace: $operatingWorkspace!,
				serviceName: service,
				externalId: triggerToDelete.external_id
			})
			sendUserToast(`${serviceConfig?.serviceDisplayName} trigger deleted`)
			triggers = triggers.filter(
				(native_trigger) => native_trigger.external_id !== triggerToDelete?.external_id
			)
			closeDeleteConfirmation()
		} catch (err: any) {
			sendUserToast(`Failed to delete trigger: ${err.body || err.message}`, true)
			isDeleting = false
		}
	}
</script>

<div class="w-full">
	{#if loading}
		{#each new Array(6) as _}
			<Skeleton layout={[[6], 0.4]} />
		{/each}
	{:else if !triggers?.length}
		<div class="text-center text-sm font-semibold text-emphasis mt-2">
			No {serviceConfig?.serviceDisplayName} triggers
		</div>
	{:else}
		<div class="border rounded-md divide-y">
			{#each triggers as trigger (trigger.external_id)}
				{@const isFlow = trigger.is_flow}
				{@const href = `${isFlow ? '/flows/get' : '/scripts/get'}/${trigger.script_path}`}
				{@const canEdit = editRights.canEditItem('trigger', trigger.script_path, {})}
				<div
					class="hover:bg-surface-hover w-full items-center px-4 py-2 gap-4 first-of-type:!border-t-0 first-of-type:rounded-t-md last-of-type:rounded-b-md flex flex-col"
				>
					<div class="w-full flex gap-3 md:gap-5 items-center">
						<RowIcon kind={isFlow ? 'flow' : 'script'} />

						<a
							href="#{encodeURIComponent(trigger.external_id)}"
							onclick={(e) => {
								if (isNewTabClick(e)) return
								onEdit?.(trigger)
							}}
							class="min-w-0 md:min-w-[8rem] grow hover:underline decoration-gray-400"
						>
							<div class="text-emphasis flex-wrap text-left text-xs font-semibold mb-1 truncate">
								{#if trigger.marked}
									<span class="text-xs">
										{@html trigger.marked}
									</span>
								{:else}
									{trigger.summary || trigger.script_path}
								{/if}
							</div>
							{#if trigger.summary}
								<div class="text-secondary text-xs truncate text-left font-normal">
									{trigger.script_path}
								</div>
							{/if}
							{#if service === 'google'}
								{@const triggerType = trigger.service_config?.triggerType}
								{@const resourceName = trigger.service_config?.resourceName}
								{@const calendarName = trigger.service_config?.calendarName}
								<div
									class="text-secondary text-xs truncate text-left font-normal flex items-center gap-1 mb-0.5"
								>
									{#if triggerType === 'calendar'}
										<GoogleCalendarIcon height="12px" width="12px" />
										Calendar: {calendarName || trigger.service_config?.calendarId || ''}
									{:else}
										<GoogleDriveIcon height="12px" width="12px" />
										Drive: {resourceName
											? resourceName
											: trigger.service_config?.resourceId
												? trigger.service_config.resourceId
												: 'All changes'}
									{/if}
								</div>
							{/if}
							<div class="text-secondary text-xs truncate text-left font-normal">
								external ID: {trigger.external_id}
							</div>
						</a>

						<div class="flex gap-2 items-center justify-end shrink-0">
							<TriggerModeToggle
								canWrite={canEdit}
								title={$triggerLock}
								triggerMode={trigger.enabled ? 'enabled' : 'disabled'}
								onToggleMode={(mode) => onToggleMode(trigger, mode)}
								hideToggleLabels
								hideDropdown
							/>
							<Button
								href={runsHref(trigger.external_id, trigger.script_path)}
								unifiedSize="md"
								startIcon={{ icon: List }}
								variant="subtle"
								wrapperClasses="max-md:hidden"
							>
								Runs
							</Button>
							<Button
								on:click={() => onEdit?.(trigger)}
								unifiedSize="md"
								startIcon={{ icon: canEdit ? Pen : Eye }}
								variant="subtle"
								wrapperClasses="max-md:hidden"
							>
								{canEdit ? 'Edit' : 'View'}
							</Button>
							<Dropdown
								size="md"
								items={[
									{
										displayName: `View ${isFlow ? 'Flow' : 'Script'}`,
										icon: Eye,
										href
									},
									{
										displayName: canEdit ? 'Edit' : 'View',
										icon: canEdit ? Pen : Eye,
										hide: wide.current,
										action: () => onEdit?.(trigger)
									},
									{
										displayName: 'View runs',
										icon: List,
										hide: wide.current,
										href: runsHref(trigger.external_id, trigger.script_path)
									},
									{
										displayName: 'Delete',
										type: 'delete' as const,
										icon: Trash,
										disabled: !canEdit,
										tooltip: $triggerLock,
										action: () => openDeleteConfirmation(trigger)
									}
								]}
							/>
						</div>
					</div>
					{#if trigger.error}
						<div class="w-full flex justify-between items-center gap-2">
							<div class="text-2xs font-normal text-red-500 truncate">
								Error: {trigger.error}
							</div>
							<Button
								size="xs"
								variant="subtle"
								startIcon={{ icon: RefreshCw }}
								disabled={!!$triggerLock}
								title={$triggerLock}
								on:click={() => onRecreate?.(trigger)}
							>
								Recreate
							</Button>
						</div>
					{/if}
				</div>
			{/each}
		</div>
	{/if}
</div>

<ConfirmationModal
	open={deleteConfirmationOpen}
	title="Delete {serviceConfig?.serviceDisplayName} trigger"
	confirmationText="Delete"
	loading={isDeleting}
	onConfirmed={confirmDeleteTrigger}
	onCanceled={closeDeleteConfirmation}
>
	<div class="flex flex-col w-full space-y-4">
		<span>Are you sure you want to delete this trigger?</span>
		{#if triggerToDelete?.external_id}
			<span>External ID: {triggerToDelete.external_id}</span>
		{/if}
		<Alert type="warning" title="Warning">
			This will permanently delete the trigger from both Windmill and {serviceConfig?.serviceDisplayName}.
			This action cannot be undone.
		</Alert>
	</div>
</ConfirmationModal>
