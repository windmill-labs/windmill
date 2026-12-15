<script lang="ts">
	import { NativeTriggerService } from '$lib/gen'
	import type { NativeServiceName } from '$lib/gen'
	import type { ExtendedNativeTrigger } from '$lib/components/triggers/native/utils'
	import {
		isServiceAvailable,
		formatTriggerDisplayName,
		getServiceConfig
	} from '$lib/components/triggers/native/utils'
	import NativeTriggerTable from '$lib/components/triggers/native/NativeTriggerTable.svelte'
	import NativeTriggerEditor from '$lib/components/triggers/native/NativeTriggerEditor.svelte'
	import { useTriggerLock } from '$lib/operatorWriteRights'
	import {
		sendUserToast,
		removeTriggerKindIfUnused,
		getLocalSetting,
		storeLocalSetting
	} from '$lib/utils'
	import { userStore, workspaceStore, roleCapabilities, usedTriggerKinds } from '$lib/stores'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import NoDirectDeployAlert from '$lib/components/NoDirectDeployAlert.svelte'
	import { Button, Alert, EmptyState, Skeleton } from '$lib/components/common'
	import { LoaderCircle, Plus, Webhook } from 'lucide-svelte'
	import GithubIcon from '$lib/components/icons/GithubIcon.svelte'
	import GoogleIcon from '$lib/components/icons/GoogleIcon.svelte'
	import NextcloudIcon from '$lib/components/icons/NextcloudIcon.svelte'
	import SearchItems from '$lib/components/SearchItems.svelte'
	import NoItemFound from '$lib/components/home/NoItemFound.svelte'
	import { page } from '$app/state'
	import Toggle from '$lib/components/Toggle.svelte'
	import ListFilters from '$lib/components/home/ListFilters.svelte'
	const triggerLock = useTriggerLock()

	type TriggerW = ExtendedNativeTrigger & { marked?: any }

	const serviceName = $derived(page.params.service_name as NativeServiceName)
	const serviceConfig = $derived(getServiceConfig(serviceName))
	const serviceIcons: Partial<Record<NativeServiceName, any>> = {
		nextcloud: NextcloudIcon,
		google: GoogleIcon,
		github: GithubIcon
	}

	let triggers: TriggerW[] = $state([])
	let loading = $state(true)
	let canDirectDeploy = $state(false)
	let serviceAvailable: boolean | undefined = $state(undefined)
	let serviceSupported = $state(true)
	let editor: NativeTriggerEditor | undefined = $state()

	// Deep link: #<external_id> opens that trigger's editor. Opening a trigger pre-sets
	// handledId: a row link opens the editor itself, before the hash moves. Ids are compared
	// decoded since the browser percent-encodes the hash.
	let handledId = ''
	$effect(() => {
		const hash = page.url.hash
		if (hash.length <= 1) {
			handledId = ''
			return
		}
		let externalId: string
		try {
			externalId = decodeURIComponent(hash.slice(1))
		} catch {
			return
		}
		if (externalId === handledId || !editor) return
		const trigger = triggers.find((t) => t.external_id === externalId)
		if (trigger) {
			handledId = externalId
			editor.openEdit(trigger.external_id, trigger.is_flow)
		}
	})

	function openEditor(trigger: TriggerW) {
		handledId = trigger.external_id
		editor?.openEdit(trigger.external_id, trigger.is_flow)
	}

	let filteredItems: TriggerW[] = $state([])
	let items: TriggerW[] = $state([])
	let preFilteredItems: TriggerW[] = $state([])
	let filter = $state('')
	let ownerFilter: string | undefined = $state(undefined)
	let nbDisplayed = $state(15)

	const FILTER_USER_FOLDER_SETTING_NAME = 'native_trigger_user_and_folders_only'
	let filterUserFolders = $state(getLocalSetting(FILTER_USER_FOLDER_SETTING_NAME) == 'true')

	$effect(() => {
		storeLocalSetting(FILTER_USER_FOLDER_SETTING_NAME, filterUserFolders ? 'true' : undefined)
	})

	function filterItemsPathsBaseOnUserFilters(item: TriggerW, filterUserFolders: boolean) {
		if ($workspaceStore == 'admins') return true
		if (filterUserFolders) {
			return (
				!item.script_path.startsWith('u/') ||
				item.script_path.startsWith('u/' + $userStore?.username + '/')
			)
		} else {
			return true
		}
	}

	$effect(() => {
		preFilteredItems =
			ownerFilter != undefined
				? triggers?.filter(
						(x) =>
							x.script_path.startsWith(ownerFilter + '/') &&
							filterItemsPathsBaseOnUserFilters(x, filterUserFolders)
					)
				: triggers?.filter((x) => filterItemsPathsBaseOnUserFilters(x, filterUserFolders))
	})

	$effect(() => {
		if ($workspaceStore) {
			ownerFilter = undefined
		}
	})

	let owners = $derived(
		Array.from(
			new Set(filteredItems?.map((x) => x.script_path.split('/').slice(0, 2).join('/')) ?? [])
		).sort()
	)

	$effect(() => {
		items = filter !== '' ? filteredItems : preFilteredItems
	})

	async function checkServiceAvailability() {
		if (!serviceConfig) {
			serviceSupported = false
			return
		}

		if ($workspaceStore) {
			serviceAvailable = await isServiceAvailable(serviceName, $workspaceStore)
			if (!serviceAvailable) {
				sendUserToast(
					`${serviceConfig.serviceDisplayName} isn't configured in this workspace`,
					true
				)
			}
		}
	}

	async function loadTriggers() {
		if (!$workspaceStore || !serviceAvailable) return

		loading = true
		try {
			const triggerList = await NativeTriggerService.listNativeTriggers({
				workspace: $workspaceStore,
				serviceName: serviceName
			})

			triggers = triggerList as TriggerW[]

			$usedTriggerKinds = removeTriggerKindIfUnused(triggers.length, serviceName, $usedTriggerKinds)
		} catch (err: any) {
			console.error('Failed to load triggers:', err)
			sendUserToast(`Failed to load triggers: ${err.body || err.message}`, true)
		} finally {
			loading = false
		}
	}

	async function syncTriggers() {
		if (!serviceConfig?.supportsSync) {
			sendUserToast('Sync is not supported for this service')
			return
		}

		if (!serviceAvailable) {
			sendUserToast(
				`Cannot sync: ${serviceConfig.serviceDisplayName} isn't configured in this workspace`,
				true
			)
			return
		}

		try {
			await NativeTriggerService.syncNativeTriggers({
				workspace: $workspaceStore!,
				serviceName: serviceName
			})

			sendUserToast(`Successfully synced ${serviceConfig.serviceDisplayName} triggers`)
			loadTriggers()
		} catch (err: any) {
			const errorMessage = err.body || err.message
			sendUserToast(`Failed to sync triggers: ${errorMessage}`, true)
		}
	}

	$effect(() => {
		// Re-run when serviceName or workspace changes (e.g. navigating between /native_triggers/nextcloud and /google)
		void serviceName
		void $workspaceStore
		triggers = []
		serviceAvailable = undefined
		loading = true
		checkServiceAvailability().then(() => {
			if (serviceAvailable) {
				loadTriggers()
			}
		})
	})
</script>

<NativeTriggerEditor bind:this={editor} service={serviceName} onUpdate={loadTriggers} />

<SearchItems
	{filter}
	items={preFilteredItems}
	bind:filteredItems
	f={(trigger) => `${formatTriggerDisplayName(trigger)}`}
/>

{#if $workspaceStore && !$roleCapabilities.visibility.triggers}
	<div class="bg-red-100 border-l-4 border-red-600 text-orange-700 p-4 m-4 mt-12" role="alert">
		<p class="font-bold">Unauthorized</p>
		<p>Page not available for your role</p>
	</div>
{:else if !serviceSupported}
	<CenteredPage>
		<div class="max-w-md mx-auto text-center py-12">
			<h2 class="text-lg font-semibold text-emphasis mb-2">Service not supported</h2>
			<p class="text-secondary text-xs mb-4">
				The service "{serviceName}" is not supported for integration triggers.
			</p>
			<p class="text-xs text-secondary">Supported services: nextcloud</p>
		</div>
	</CenteredPage>
{:else}
	<CenteredPage>
		<PageHeader
			title="{serviceConfig?.serviceDisplayName || serviceName} triggers"
			tooltip="Integration triggers managed externally by {serviceConfig?.serviceDisplayName ||
				serviceName}. These are more efficient than regular triggers as they're handled directly by the service provider."
		>
			<Button
				unifiedSize="md"
				variant="accent"
				startIcon={{ icon: Plus }}
				on:click={() => editor?.openNew()}
				disabled={!serviceAvailable || !!$triggerLock || !canDirectDeploy}
				title={$triggerLock}
			>
				New&nbsp;{serviceConfig?.serviceDisplayName || serviceName} trigger
			</Button>
		</PageHeader>
		<NoDirectDeployAlert kind="trigger" onUpdateCanEditStatus={(v) => (canDirectDeploy = v)} />

		{#if serviceAvailable === false}
			<Alert
				title="{serviceConfig?.serviceDisplayName || serviceName} triggers are not available"
				type="warning"
			>
				<div class="flex flex-col gap-2 mt-2">
					{serviceConfig?.serviceDisplayName || serviceName} isn't configured in this workspace yet.
					<div class="flex gap-2">
						<Button variant="accent" href="/workspace_settings?tab=native_triggers">
							Manage integration triggers
						</Button>
						<Button variant="subtle" onclick={() => checkServiceAvailability()}>Retry check</Button>
					</div>
				</div>
			</Alert>
		{:else if serviceAvailable}
			<div class="w-full h-full flex flex-col">
				<div class="w-full pb-4 pt-6">
					<input
						type="text"
						placeholder="Search {serviceConfig?.serviceDisplayName || serviceName} triggers"
						bind:value={filter}
						class="search-item mb-2"
					/>
					<ListFilters syncQuery bind:selectedFilter={ownerFilter} filters={owners} />
					<div class="flex flex-row items-center justify-end gap-4">
						{#if $userStore?.is_super_admin && $userStore.username.includes('@')}
							<Toggle size="xs" bind:checked={filterUserFolders} options={{ right: 'Only f/*' }} />
						{:else if $userStore?.is_admin || $userStore?.is_super_admin}
							<Toggle
								size="xs"
								bind:checked={filterUserFolders}
								options={{ right: `Only u/${$userStore.username} and f/*` }}
							/>
						{/if}
					</div>
				</div>

				{#if loading}
					{#each new Array(6) as _}
						<Skeleton layout={[[6], 0.4]} />
					{/each}
				{:else if !triggers?.length}
					<EmptyState
						icon={serviceIcons[serviceName] ?? Webhook}
						title="No {serviceConfig?.serviceDisplayName || serviceName} triggers yet"
						description="{serviceConfig?.serviceDisplayName ||
							serviceName} manages these triggers on its side, so events reach Windmill without a worker polling for them."
						action={{
							label: `Add a ${serviceConfig?.serviceDisplayName || serviceName} trigger`,
							icon: Plus,
							onClick: () => editor?.openNew(),
							disabled: !!$triggerLock || !canDirectDeploy,
							title: $triggerLock,
							aiId: 'native-triggers-empty-add',
							aiNavigation: true,
							aiDescription: 'Add integration trigger'
						}}
					/>
				{:else if items?.length}
					<NativeTriggerTable
						service={serviceName}
						triggers={items.slice(0, nbDisplayed)}
						{loading}
						onEdit={openEditor}
						onRecreate={(trigger) => editor?.openRecreate(trigger)}
						onSync={syncTriggers}
						onUpdate={loadTriggers}
					/>
				{:else}
					<NoItemFound />
				{/if}
			</div>
			{#if items && items?.length > 15 && nbDisplayed < items.length}
				<span class="text-xs font-normal text-primary"
					>{nbDisplayed} items out of {items.length}
					<button class="ml-4 font-semibold text-emphasis" onclick={() => (nbDisplayed += 30)}
						>load 30 more</button
					></span
				>
			{/if}
		{:else}
			<div class="flex flex-col items-center justify-center h-64 gap-3">
				<LoaderCircle class="animate-spin text-accent-primary" size={32} />
				<div class="text-secondary text-xs"
					>Checking {serviceConfig?.serviceDisplayName || serviceName} availability...</div
				>
			</div>
		{/if}
	</CenteredPage>
{/if}
