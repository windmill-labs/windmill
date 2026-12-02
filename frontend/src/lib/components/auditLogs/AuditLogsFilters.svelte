<script lang="ts" module>
	async function loadResources(workspace: string): Promise<string[]> {
		const r = await ResourceService.listResource({ workspace })
		const sPaths = await ScriptService.listScriptPaths({ workspace })
		const fPaths = await FlowService.listFlowPaths({ workspace })
		const a = await AppService.listApps({ workspace })
		return r
			.map((r) => r.path)
			.concat(sPaths)
			.concat(fPaths)
			.concat(a.map((a) => a.path))
			.sort()
	}
</script>

<script lang="ts">
	import { goto } from '$lib/navigation'
	import type { ActionKind } from '$lib/common'

	import Button from '$lib/components/common/button/Button.svelte'
	import TimeframeSelect, {
		auditTimeframes,
		useSyncedTimeframe
	} from '$lib/components/runs/TimeframeSelect.svelte'
	import {
		type AuditLog,
		ResourceService,
		UserService,
		ScriptService,
		FlowService,
		AppService
	} from '$lib/gen'

	import { userStore, workspaceStore } from '$lib/stores'
	import { ChevronDown, Download } from 'lucide-svelte'
	import { onDestroy, onMount, untrack } from 'svelte'
	import ToggleButtonGroup from '../common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '../common/toggleButton-v2/ToggleButton.svelte'
	import Select from '../select/Select.svelte'
	import { usePromise } from '$lib/svelte5Utils.svelte'
	import { safeSelectItems } from '../select/utils.svelte'
	import { sendUserToast } from '$lib/toast'
	import TextInput from '../text_input/TextInput.svelte'
	import { isUuid } from '$lib/utils/uuid'

	let usernames: string[] | undefined = $state()
	let resources = usePromise(() => loadResources($workspaceStore!), { loadInit: false })

	interface Props {
		logs?: AuditLog[]
		username?: string
		before?: string | undefined
		after?: string | undefined
		perPage?: number | undefined
		operation?: string
		resource?: string | undefined
		/** Only the entries about this run. */
		jobId?: string | undefined
		/** Only the entries made with this token, by its prefix. */
		tokenPrefix?: string | undefined
		actionKind?: ActionKind | 'all'
		scope?: undefined | 'all_workspaces' | 'instance'
		loading?: boolean
		/** Lay the filters out in a row (the page header band) rather than stacked (the popover). */
		inline?: boolean
		onRefresh?: () => void
	}

	let {
		logs = undefined,
		username = $bindable('all'),
		before = $bindable(undefined),
		after = $bindable(undefined),
		perPage = $bindable(100),
		operation = $bindable(),
		resource = $bindable() as string | undefined,
		jobId = $bindable(),
		tokenPrefix = $bindable(),
		actionKind = $bindable(undefined),
		scope = $bindable(undefined),
		loading = false,
		inline = false,
		onRefresh
	}: Props = $props()

	$effect.pre(() => {
		if (operation == undefined) {
			operation = 'all'
		}
		if (resource == undefined) {
			resource = 'all'
		}
		if (actionKind == undefined) {
			actionKind = 'all'
		}
	})

	async function loadUsers() {
		usernames =
			$userStore?.is_admin || $userStore?.is_super_admin
				? await UserService.listUsernames({ workspace: $workspaceStore! })
				: [$userStore?.username ?? '']
	}

	function updateQueryParams() {
		const queryParams: string[] = []

		function addQueryParam(key: string, value: string | number | undefined | null) {
			if (value !== undefined && value !== null && value !== '' && value !== 'all') {
				queryParams.push(`${key}=${encodeURIComponent(value)}`)
			}
		}

		addQueryParam('username', username)
		addQueryParam('perPage', perPage)
		addQueryParam('before', before)
		addQueryParam('after', after)
		addQueryParam('operation', operation)
		addQueryParam('resource', resource)
		addQueryParam('job_id', jobId?.trim())
		addQueryParam('token', tokenPrefix?.trim())
		addQueryParam('actionKind', actionKind)
		if (scope && $workspaceStore == 'admins') {
			addQueryParam('scope', scope)
			addQueryParam('workspace', 'admins')
		}
		const query = '?' + queryParams.join('&')
		goto(query, { replaceState: true, keepFocus: true })
	}

	window.addEventListener('popstate', handlePopState)

	function handlePopState() {
		const urlSearchParams = new URLSearchParams(window.location.search)
		username = urlSearchParams.get('username') ?? 'all'
		before = urlSearchParams.get('before') ?? undefined
		after = urlSearchParams.get('after') ?? undefined
		perPage = Number(urlSearchParams.get('perPage')) || 100
		operation = urlSearchParams.get('operation') ?? 'all'
		resource = urlSearchParams.get('resource') ?? undefined
		jobId = urlSearchParams.get('job_id') ?? undefined
		tokenPrefix = urlSearchParams.get('token') ?? undefined

		actionKind = (urlSearchParams.get('actionKind') as ActionKind) ?? 'all'
	}

	onDestroy(() => {
		window.removeEventListener('popstate', handlePopState)
	})

	const operations = {
		JOBS_RUN: 'jobs.run',
		JOBS_RUN_SCRIPT: 'jobs.run.script',
		JOBS_RUN_PREVIEW: 'jobs.run.preview',
		JOBS_RUN_FLOW: 'jobs.run.flow',
		JOBS_RUN_FLOW_PREVIEW: 'jobs.run.flow_preview',
		JOBS_RUN_SCRIPT_HUB: 'jobs.run.script_hub',
		JOBS_RUN_DEPENDENCIES: 'jobs.run.dependencies',
		JOBS_RUN_IDENTITY: 'jobs.run.identity',
		JOBS_RUN_NOOP: 'jobs.run.noop',
		JOBS_FLOW_DEPENDENCIES: 'jobs.flow_dependencies',
		JOBS_APP_DEPENDENCIES: 'jobs.app_dependencies',
		JOBS: 'jobs',
		JOBS_CANCEL: 'jobs.cancel',
		JOBS_FORCE_CANCEL: 'jobs.force_cancel',
		JOBS_RUN_NOW: 'jobs.run_now',
		JOBS_DISAPPROVAL: 'jobs.disapproval',
		JOBS_DELETE: 'jobs.delete',
		JOBS_SHARE_PUBLICLY: 'jobs.share_publicly',
		ACCOUNT_DELETE: 'account.delete',
		AI_REQUEST: 'ai.request',
		RESOURCES_CREATE: 'resources.create',
		RESOURCES_UPDATE: 'resources.update',
		RESOURCES_DELETE: 'resources.delete',
		RESOURCE_TYPES_CREATE: 'resource_types.create',
		RESOURCE_TYPES_UPDATE: 'resource_types.update',
		RESOURCE_TYPES_DELETE: 'resource_types.delete',
		SCHEDULE_CREATE: 'schedule.create',
		SCHEDULE_SETENABLED: 'schedule.setenabled',
		SCHEDULE_EDIT: 'schedule.edit',
		SCHEDULE_DELETE: 'schedule.delete',
		SCRIPTS_CREATE: 'scripts.create',
		SCRIPTS_UPDATE: 'scripts.update',
		SCRIPTS_ARCHIVE: 'scripts.archive',
		SCRIPTS_DELETE: 'scripts.delete',
		USERS_CREATE: 'users.create',
		USERS_DELETE: 'users.delete',
		USERS_SETPASSWORD: 'users.setpassword',
		USERS_UPDATE: 'users.update',
		USERS_LOGIN: 'users.login',
		USERS_LOGIN_FAILURE: 'users.login_failure',
		USERS_LOGOUT: 'users.logout',
		USERS_ACCEPT_INVITE: 'users.accept_invite',
		USERS_DECLINE_INVITE: 'users.decline_invite',
		USERS_TOKEN_CREATE: 'users.token.create',
		USERS_TOKEN_DELETE: 'users.token.delete',
		USERS_ADD_TO_WORKSPACE: 'users.add_to_workspace',
		USERS_ADD_GLOBAL: 'users.add_global',
		USERS_IMPERSONATE: 'users.impersonate',
		USERS_LEAVE_WORKSPACE: 'users.leave_workspace',
		USERS_SCIM_CREATE: 'users.scim_create',
		USERS_SCIM_DELETE: 'users.scim_delete',
		USERS_SCIM_UPDATE: 'users.scim_update',
		OAUTH_LOGIN: 'oauth.login',
		OAUTH_LOGIN_FAILURE: 'oauth.login_failure',
		OAUTH_SIGNUP: 'oauth.signup',
		VARIABLES_CREATE: 'variables.create',
		VARIABLES_DELETE: 'variables.delete',
		VARIABLES_UPDATE: 'variables.update',
		FLOWS_CREATE: 'flows.create',
		FLOWS_UPDATE: 'flows.update',
		FLOWS_DELETE: 'flows.delete',
		FLOWS_ARCHIVE: 'flows.archive',
		APPS_CREATE: 'apps.create',
		APPS_UPDATE: 'apps.update',
		APPS_DELETE: 'apps.delete',
		FOLDER_CREATE: 'folder.create',
		FOLDER_UPDATE: 'folder.update',
		FOLDER_DELETE: 'folder.delete',
		FOLDER_ADD_OWNER: 'folder.add_owner',
		FOLDER_REMOVE_OWNER: 'folder.remove_owner',
		GROUP_CREATE: 'group.create',
		GROUP_DELETE: 'group.delete',
		GROUP_EDIT: 'group.edit',
		GROUP_ADDUSER: 'group.adduser',
		GROUP_REMOVEUSER: 'group.removeuser',
		IGROUP_CREATE: 'igroup.create',
		IGROUP_DELETE: 'igroup.delete',
		IGROUP_ADDUSER: 'igroup.adduser',
		IGROUP_REMOVEUSER: 'igroup.removeuser',
		INSTANCE_GROUPS_SCIM_CREATE: 'instance_groups.scim_create',
		INSTANCE_GROUPS_SCIM_DELETE: 'instance_groups.scim_delete',
		INSTANCE_GROUPS_SCIM_UPDATE: 'instance_groups.scim_update',
		INSTANCE_GROUPS_JIT_ADDUSER: 'instance_groups.jit_adduser',
		INSTANCE_GROUPS_JIT_REMOVEUSER: 'instance_groups.jit_removeuser',
		VARIABLES_DECRYPT_SECRET: 'variables.decrypt_secret',
		WORKSPACES_READ_ENCRYPTION_KEY: 'workspaces.read_encryption_key',
		WORKSPACES_EDIT_COMMAND_SCRIPT: 'workspaces.edit_command_script',
		WORKSPACES_EDIT_DEPLOY_TO: 'workspaces.edit_deploy_to',
		WORKSPACES_EDIT_AUTO_INVITE_DOMAIN: 'workspaces.edit_auto_invite_domain',
		WORKSPACES_EDIT_WEBHOOK: 'workspaces.edit_webhook',
		WORKSPACES_EDIT_COPILOT_CONFIG: 'workspaces.edit_copilot_config',
		WORKSPACES_EDIT_ERROR_HANDLER: 'workspaces.edit_error_handler',
		WORKSPACES_CREATE: 'workspaces.create',
		WORKSPACES_UPDATE: 'workspaces.update',
		WORKSPACES_ARCHIVE: 'workspaces.archive',
		WORKSPACES_UNARCHIVE: 'workspaces.unarchive',
		WORKSPACES_DELETE: 'workspaces.delete'
	}

	function downloadAuditLogsAsJson() {
		if (!logs || logs.length === 0) {
			sendUserToast('No audit logs to download', true)
			return
		}

		const jsonContent = JSON.stringify(logs, null, 2)
		const blob = new Blob([jsonContent], { type: 'application/json' })
		const url = URL.createObjectURL(blob)

		const timestamp = new Date().toISOString().replace(/[:.]/g, '-')
		const filename = `audit_logs_${$workspaceStore}_${timestamp}.json`

		const link = document.createElement('a')
		link.href = url
		link.download = filename
		document.body.appendChild(link)
		link.click()
		document.body.removeChild(link)
		URL.revokeObjectURL(url)
	}

	onMount(() => {
		loadUsers()
		resources.refresh()
	})

	// observe all the variables that should be reflected in the url
	$effect(() => {
		;[username, perPage, before, after, operation, resource, jobId, tokenPrefix, actionKind, scope]
		untrack(() => updateQueryParams())
	})

	// The bounds stay the filters' own `after`/`before`, because the timeline's zoom writes them
	// too; picking a preset resolves it to a concrete pair here rather than keeping a label that
	// the chart could then contradict.
	const _timeframe = useSyncedTimeframe(
		auditTimeframes,
		() => ({ minTs: after, maxTs: before }),
		(v) => {
			const { minTs, maxTs } = v.timeframe
				? (auditTimeframes.find((t) => t.label === v.timeframe)?.computeMinMax() ?? {
						minTs: null,
						maxTs: null
					})
				: { minTs: v.minTs ?? null, maxTs: v.maxTs ?? null }
			after = minTs ?? undefined
			before = maxTs ?? undefined
		}
	)
</script>

<!-- No labels above the controls: each one says what it filters while it is unset ("all usernames"),
     and once it is set the value names the field by itself. That halves the row's height, which is
     what lets it sit in the header band, and halves its width, which is what lets it stay there.
     `inline` rather than a breakpoint: the caller measures whether the row fits the width the band
     leaves it, which a media query cannot see — the sidebar, a side panel and the filters' own
     values all move that width without moving the viewport's. -->
<div class={inline ? 'flex flex-row gap-2 items-center pr-2' : 'flex flex-col gap-2'}>
	{#if $workspaceStore == 'admins'}
		<div class="flex min-w-0 shrink-0">
			<ToggleButtonGroup
				selected={scope ?? 'admins'}
				on:selected={({ detail }) => {
					scope = detail === 'admins' ? undefined : detail
				}}
			>
				{#snippet children({ item })}
					<ToggleButton
						value={'admins'}
						label="Admins"
						tooltip="Displays events from the admins workspace only."
						{item}
					/>
					<ToggleButton
						value="all_workspaces"
						label="All"
						tooltip="Displays events from all workspaces."
						{item}
					/>
					<ToggleButton
						value="instance"
						label="Instance"
						tooltip="Displays instance-scope events, such as user logins and registrations, instance user and group management, and worker configuration changes."
						{item}
					/>
				{/snippet}
			</ToggleButtonGroup>
		</div>
	{/if}
	<!-- The same control the runs page uses: presets and a two-calendar range in one popover,
	     in place of the two date fields this row used to carry. -->
	<TimeframeSelect
		unifiedSize="sm"
		items={auditTimeframes}
		bind:value={_timeframe.val}
		{loading}
		wrapperClasses="shrink-0"
		onClick={() => {
			loadUsers()
			resources.refresh()
			onRefresh?.()
		}}
	/>

	<div class="w-40 min-w-0 shrink">
		<Select
			class="w-full"
			size="sm"
			bind:value={username}
			RightIcon={ChevronDown}
			items={usernames
				? [
						...($userStore?.is_admin || $userStore?.is_super_admin
							? [{ value: 'all', label: 'all usernames' }]
							: []),
						...usernames.map((e) => ({
							value: e,
							label: e,
							disabled: e !== username && !$userStore?.is_admin && !$userStore?.is_super_admin
						}))
					]
				: []}
		/>
	</div>
	<div class="w-40 min-w-0 shrink">
		<Select
			class="w-full"
			size="sm"
			onCreateItem={(r) => (resources.value?.push(r), (resource = r))}
			createText="Press enter to use this value"
			bind:value={resource}
			items={[{ value: 'all', label: 'all resources' }, ...safeSelectItems(resources.value ?? [])]}
			inputClass="dark:!bg-gray-700"
			RightIcon={ChevronDown}
		/>
	</div>

	<div class="w-40 min-w-0 shrink">
		<TextInput
			size="sm"
			bind:value={jobId}
			error={!!jobId?.trim() && !isUuid(jobId)}
			inputProps={{ placeholder: 'all runs', title: 'Only the entries about this run ID' }}
		/>
	</div>

	<div class="w-40 min-w-0 shrink">
		<TextInput
			size="sm"
			bind:value={tokenPrefix}
			inputProps={{
				placeholder: 'all tokens',
				title: 'Only the entries made with this token, by its prefix'
			}}
		/>
	</div>

	<div class="w-40 min-w-0 shrink">
		<Select
			class="w-full"
			size="sm"
			bind:value={operation}
			items={[
				{ value: 'all', label: 'all operations' },
				...Object.values(operations).map((r) => ({ value: r, label: r }))
			]}
			inputClass="dark:!bg-gray-700"
			RightIcon={ChevronDown}
		/>
	</div>

	<div class="w-36 min-w-0 shrink">
		<Select
			class="w-full"
			size="sm"
			bind:value={actionKind}
			RightIcon={ChevronDown}
			items={[
				{ value: 'all', label: 'all actions' },
				{ value: 'create', label: 'Create' },
				{ value: 'update', label: 'Update' },
				{ value: 'delete', label: 'Delete' },
				{ value: 'execute', label: 'Execute' }
			]}
		/>
	</div>

	<div class="flex flex-row items-center gap-1">
		<Button
			variant="subtle"
			on:click={() => {
				after = undefined
				before = undefined
				username = 'all'
				operation = 'all'
				actionKind = 'all'
				perPage = 100
				resource = 'all'
				jobId = undefined
				tokenPrefix = undefined
				scope = undefined
			}}
			unifiedSize="sm"
		>
			Clear filters
		</Button>
		<Button
			variant="subtle"
			on:click={downloadAuditLogsAsJson}
			unifiedSize="sm"
			title="Downloads currently displayed logs only (up to {perPage} entries)"
			startIcon={{ icon: Download }}
			iconOnly
		/>
	</div>
</div>
