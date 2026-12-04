<script lang="ts" module>
	import { AUDIT_OPERATIONS } from './auditOperations'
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

	const operationItems = $derived([
		{ value: 'all', label: 'all operations' },
		...(operation && operation !== 'all' && !AUDIT_OPERATIONS.includes(operation)
			? [operation]
			: []
		).map((r) => ({ value: r, label: r })),
		...AUDIT_OPERATIONS.map((r) => ({ value: r, label: r }))
	])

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
			items={operationItems}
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
