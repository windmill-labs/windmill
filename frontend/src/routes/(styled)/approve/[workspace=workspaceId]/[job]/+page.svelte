<script lang="ts">
	import { runPageHref } from '$lib/itemPath'
	import { type Job, JobService } from '$lib/gen'
	import Button from '$lib/components/common/button/Button.svelte'
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { sendUserToast } from '$lib/toast'
	import FlowMetadata from '$lib/components/FlowMetadata.svelte'
	import JobArgs from '$lib/components/JobArgs.svelte'
	import { onDestroy, onMount, untrack } from 'svelte'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import { enterpriseLicense, userStore, workspaceStore } from '$lib/stores'
	import Login from '$lib/components/Login.svelte'
	import { AlertTriangle, ExternalLink } from 'lucide-svelte'
	import { mergeSchema } from '$lib/common'
	import { displayDate, emptyString } from '$lib/utils'
	import { Alert } from '$lib/components/common'
	import DenyReason from '$lib/components/approvals/DenyReason.svelte'
	import { getUserExt } from '$lib/user'
	import { setLicense } from '$lib/enterpriseUtils'
	import DisplayResult from '$lib/components/DisplayResult.svelte'
	import ScheduleEditor from '$lib/components/triggers/schedules/ScheduleEditor.svelte'
	import FlowGraphV2 from '$lib/components/graph/FlowGraphV2.svelte'
	import MinimalApprovalSkin from '$lib/components/approvals/MinimalApprovalSkin.svelte'
	import { page } from '$app/state'

	$workspaceStore = page.params.workspace
	let rd = page.url.href.replace(page.url.origin, '')
	let token = page.url.searchParams.get('token') ?? undefined

	let job: Job | undefined = $state(undefined)
	let approvalInfo: any = $state(undefined)
	let completed = $state(false)
	let error: string | undefined = $state(undefined)
	let default_payload: any = $state({})
	let loading = $state(false)
	let valid = $state(true)
	let actionTaken: 'approved' | 'denied' | undefined = $state(undefined)
	// Whether the current visitor is a logged-in member of this workspace — if so we can
	// surface a clear, ready-to-use run-details link (the view token grants them access).
	let isWorkspaceMember = $state(false)

	let pollInterval: number | undefined = undefined
	let scheduleEditor: ScheduleEditor | undefined = $state(undefined)

	setLicense()

	onMount(() => {
		window.onunhandledrejection = (event: PromiseRejectionEvent) => {
			event.preventDefault()
			pollInterval && clearInterval(pollInterval)
			if (event.reason?.message) {
				const { message, body } = event.reason
				if (body) {
					sendUserToast(`${body}`, true)
					error = body.toString()
				} else {
					sendUserToast(`${message}`, true)
					error = message.toString()
				}
			}
		}
		loadData()
		pollInterval = setInterval(loadData, 2000)
		getUserExt(page.params.workspace ?? '').then((u) => (isWorkspaceMember = !!u))
	})

	onDestroy(() => {
		pollInterval && clearInterval(pollInterval)
	})

	async function loadData() {
		try {
			error = undefined
			approvalInfo = await JobService.getApprovalInfo({
				workspace: page.params.workspace ?? '',
				jobId: page.params.job ?? '',
				token
			})
		} catch (e: any) {
			error = e?.body ?? e?.message ?? 'Failed to load approval info'
			pollInterval && clearInterval(pollInterval)
			return
		}
		try {
			job = (await JobService.getJob({
				workspace: page.params.workspace ?? '',
				id: page.params.job ?? '',
				approvalToken: token,
				noCode: true,
				noLogs: true
			})) as Job
			completed = job?.type === 'CompletedJob'
			if (completed) {
				pollInterval && clearInterval(pollInterval)
			}
		} catch {
			// Job details are optional — page works with just approvalInfo
		}
	}

	async function loadUser() {
		userStore.set(await getUserExt(page.params.workspace ?? ''))
	}

	async function resume() {
		loading = true
		try {
			await JobService.resumeSuspended({
				workspace: page.params.workspace ?? '',
				jobId: page.params.job ?? '',
				requestBody: {
					payload: default_payload,
					approval_token: token,
					approved: true
				}
			})
			sendUserToast('Flow approved')
			actionTaken = 'approved'
			loadData()
		} catch (e: any) {
			sendUserToast(e?.body ?? e?.message ?? 'Failed to approve', true)
			error = e?.body ?? e?.message
		} finally {
			loading = false
		}
	}

	async function cancel(reason: string | undefined) {
		loading = true
		try {
			await JobService.resumeSuspended({
				workspace: page.params.workspace ?? '',
				jobId: page.params.job ?? '',
				requestBody: {
					payload: reason ? { reason } : undefined,
					approval_token: token,
					approved: false
				}
			})
			sendUserToast('Flow denied!')
			actionTaken = 'denied'
			loadData()
		} catch (e: any) {
			sendUserToast(e?.body ?? e?.message ?? 'Failed to cancel', true)
			error = e?.body ?? e?.message
		} finally {
			loading = false
		}
	}

	// When the step requires auth and the caller isn't an authorized approver, the backend
	// strips the approval details (form, description, args, approvers) and getJob is denied.
	// Hide the empty detail scaffolding and show only the sign-in / not-authorized state.
	let isLocked = $derived(!!approvalInfo?.user_auth_required && !approvalInfo?.can_approve)
	// Carry the share-read-link token so a workspace-member approver can open the run
	// details of a flow they don't otherwise have read access to. Build from the route
	// params (not `job`): `getJob` is fire-and-forget and gets denied for exactly the
	// approver this link serves, leaving `job` undefined — and `page.params.job` is the
	// flow id the token is minted for anyway.
	let runDetailsHref = $derived.by(() => {
		let url = runPageHref(page.params.job ?? '', page.params.workspace)
		if (!url) return undefined
		if (approvalInfo?.view_token) {
			url += `&view_token=${encodeURIComponent(approvalInfo.view_token)}`
		}
		return url
	})
	let isWac = $derived(!!(job as any)?.workflow_as_code_status)
	let skin = $derived(approvalInfo?.skin ?? 'detailed')
	// Left blank until the approval info names the skin, so neither skin flashes the other's title.
	let title = $derived(
		!approvalInfo && !error
			? ''
			: skin === 'minimal'
				? approvalInfo?.step_summary || approvalInfo?.flow_summary || 'Approval request'
				: `Approval for resuming of ${isWac ? 'workflow' : 'flow'}`
	)
	let filteredArgs = $derived.by(() => {
		if (!job?.args) return job?.args
		const args = { ...(job.args as any) }
		delete args['_MODULES']
		return args
	})
	let rawFormSchema = $derived(approvalInfo?.form_schema?.schema ?? approvalInfo?.form_schema ?? {})
	let schema = $derived.by(() => {
		if (
			!rawFormSchema ||
			typeof rawFormSchema !== 'object' ||
			Object.keys(rawFormSchema).length === 0
		)
			return {}
		// If the schema already has 'properties', use it as-is (classic flow format)
		if ('properties' in rawFormSchema) return rawFormSchema
		// Otherwise wrap as properties (WAC format: form.schema is a flat map of field definitions)
		return { properties: rawFormSchema, order: Object.keys(rawFormSchema) }
	})
	let hasForm = $derived(schema && typeof schema === 'object' && Object.keys(schema).length > 0)
	let selfApprovalDisabled = $derived(
		approvalInfo?.approval_conditions?.self_approval_disabled ?? false
	)
	let isSelfApprovalBypass = $derived(
		selfApprovalDisabled &&
			$userStore &&
			$userStore.email === (job as any)?.email &&
			($userStore.is_admin || $userStore.is_super_admin)
	)

	let defaultArgsApplied = false
	$effect(() => {
		if (approvalInfo && !defaultArgsApplied) {
			defaultArgsApplied = true
			default_payload = approvalInfo.default_args ?? {}
		}
	})

	$effect(() => {
		if (approvalInfo?.user_auth_required && !$userStore) {
			untrack(() => loadUser())
		}
	})
</script>

<ScheduleEditor bind:this={scheduleEditor} />

<CenteredModal
	{title}
	loading={!approvalInfo && !error}
	centerVertically={false}
	showVersion={false}
>
	{#if error}
		<div class="space-y-6">
			{#if error.includes('logged in') || error.includes('sign in') || error.includes('Not authorized')}
				<div class="flex flex-row gap-4 justify-center">
					<AlertTriangle />
					<p class="text-lg">Not authorized</p>
				</div>
				<p class="text-sm">{error}</p>
				<Login {rd} />
			{:else if error.includes('Permission denied') || error.includes('Self-approval')}
				<div class="flex flex-row gap-4 justify-center">
					<AlertTriangle />
					<p class="text-lg">Permission denied</p>
				</div>
				<p class="text-sm">{error}</p>
			{:else}
				<div class="flex flex-row gap-4 justify-center">
					<AlertTriangle />
					<p class="text-lg">Error</p>
				</div>
				<p class="text-sm">{error}</p>
			{/if}
		</div>
	{:else if approvalInfo && skin === 'minimal'}
		<MinimalApprovalSkin
			{approvalInfo}
			{job}
			{completed}
			{actionTaken}
			{loading}
			{schema}
			{hasForm}
			bind:args={default_payload}
			bind:valid
			{isLocked}
			isSelfApprovalBypass={!!isSelfApprovalBypass}
			{isWorkspaceMember}
			{runDetailsHref}
			{rd}
			onApprove={resume}
			onReject={cancel}
		/>
	{:else if approvalInfo}
		{#if !isLocked}
			<div class="flex flex-row justify-between flex-wrap sm:flex-nowrap gap-x-4">
				<div class="w-full">
					<h2 class="text-sm font-semibold text-emphasis">Approvers</h2>
					<div class="mt-2 text-xs font-normal text-primary">
						{#if approvalInfo.approvers?.length > 0}
							<!-- Worded as the run page's Approvals card words it. -->
							{#if approvalInfo.required_events}
								<p class="text-secondary mb-1">
									{approvalInfo.approvers.length} of {approvalInfo.required_events} approvals
								</p>
							{/if}
							<ul>
								{#each approvalInfo.approvers as a}
									<li>
										{a.approver}
										{#if a.approved_at}
											<span class="text-hint">· {displayDate(a.approved_at)}</span>
										{/if}
									</li>
								{/each}
							</ul>
						{:else}
							<p class="text-xs text-secondary">
								No current approvers for this step (approval steps can require more than one
								approval)
							</p>
						{/if}
					</div>
				</div>
				<div class="w-full">
					{#if job && job.raw_flow}
						<FlowMetadata {job} {scheduleEditor} />
					{/if}
				</div>
			</div>

			{#if !completed}
				<h2 class="mt-4 mb-2 text-sm font-semibold text-emphasis">
					{isWac ? 'Workflow' : 'Flow'} arguments
				</h2>
				<JobArgs
					id={job?.id}
					workspace={job?.workspace_id ?? $workspaceStore ?? 'no_w'}
					args={filteredArgs}
				/>
			{/if}
		{/if}

		<div class="mt-8"></div>

		<div class="flex flex-col gap-4 p-4 rounded-md bg-surface-tertiary border border-border-light">
			{#if completed}
				<Alert type="info" title="Flow completed">
					The flow is not running anymore. You cannot cancel or resume it.
				</Alert>
			{:else if actionTaken}
				<Alert type="info" title={actionTaken === 'approved' ? 'Flow approved' : 'Flow denied'}>
					{actionTaken === 'approved'
						? 'You have approved this flow. Waiting for it to complete...'
						: 'You have denied this flow. Waiting for it to complete...'}
				</Alert>
			{/if}

			{#if approvalInfo.description != undefined}
				<DisplayResult noControls result={approvalInfo.description} />
			{/if}

			{#if hasForm && !completed}
				{#if emptyString($enterpriseLicense)}
					<Alert type="warning" title="Adding a form to the approval page is an EE feature" />
				{:else}
					<SchemaForm
						onlyMaskPassword
						noVariablePicker
						bind:isValid={valid}
						schema={mergeSchema(schema, approvalInfo?.enums ?? {})}
						bind:args={default_payload}
					/>
				{/if}
			{/if}

			{#if !completed && !actionTaken && approvalInfo.can_approve}
				<div class="w-max-md flex flex-row gap-x-4 gap-y-4 justify-between w-full flex-wrap">
					{#if approvalInfo.hide_cancel !== true}
						<DenyReason confirmLabel="Deny" disabled={loading} onDeny={cancel}>
							{#snippet button()}
								<Button
									variant="default"
									destructive
									unifiedSize="lg"
									disabled={loading}
									nonCaptureEvent
								>
									Deny
								</Button>
							{/snippet}
						</DenyReason>
					{:else}
						<div></div>
					{/if}
					<Button variant="accent" onclick={resume} unifiedSize="lg" disabled={!valid || loading}>
						Approve
					</Button>
				</div>
			{:else if !completed && !actionTaken && !approvalInfo.can_approve}
				{#if approvalInfo.user_auth_required && !$userStore}
					<Login {rd} />
				{:else}
					<div class="text-sm text-secondary space-y-1">
						<p>You are not authorized to approve this flow.</p>
						{#if approvalInfo.approval_conditions?.self_approval_disabled && $userStore && $userStore.email === (job as any)?.email}
							<p class="text-yellow-600">Self-approval is disabled for this step.</p>
						{/if}
						{#if approvalInfo.approval_conditions?.user_groups_required?.length > 0}
							<p
								>Only members of the following groups can approve: <b
									>{approvalInfo.approval_conditions.user_groups_required.join(', ')}</b
								></p
							>
						{/if}
					</div>
				{/if}
			{:else if completed}
				<!-- already shown above -->
			{/if}

			{#if !completed && isSelfApprovalBypass}
				<Alert type="warning" title="Warning">
					As an administrator, by resuming or cancelling this stage of the flow, you bypass the
					self-approval interdiction.
				</Alert>
			{/if}
		</div>

		{#if !isLocked}
			<div class="mt-4 flex flex-row flex-wrap justify-between">
				{#if isWorkspaceMember}
					<Button
						unifiedSize="sm"
						variant="default"
						href={runDetailsHref}
						target="_blank"
						endIcon={{ icon: ExternalLink }}
					>
						Open run details
					</Button>
				{:else}
					<a class="text-accent text-xs" target="_blank" rel="noreferrer" href={runDetailsHref}>
						Open run details (require auth) <ExternalLink size={12} class="inline" />
					</a>
				{/if}
			</div>
		{/if}

		{#if job && job.raw_flow && !completed}
			<h2 class="mt-10 text-sm font-semibold text-emphasis mb-2">Flow details</h2>
			<div class="rounded-md overflow-hidden">
				<FlowGraphV2
					workspace={job.workspace_id}
					triggerNode={false}
					earlyStop={job.raw_flow?.skip_expr !== undefined}
					cache={job.raw_flow?.cache_ttl !== undefined}
					modules={job.raw_flow?.modules}
					failureModule={job.raw_flow?.failure_module}
					preprocessorModule={job.raw_flow?.preprocessor_module}
					notSelectable
				/>
			</div>
		{/if}
	{:else}
		<p class="text-sm text-secondary">Loading...</p>
	{/if}
</CenteredModal>
