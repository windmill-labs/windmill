<!-- `@(root)` skips the (logged) layout on purpose: that layout renders nothing but
     "Loading user..." until `$userStore` is set, and `$userStore` is only ever filled in
     for a chosen workspace. An MCP client sends the browser straight here after login, so
     in gateway mode there is no workspace yet — picking one is what this page is for. -->
<script lang="ts">
	import { page } from '$app/state'
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { Alert, Badge, Button } from '$lib/components/common'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import McpAccessPicker, {
		mcpAccessOf,
		type McpAccess
	} from '$lib/components/mcp/McpAccessPicker.svelte'
	import McpWorkspaceAccessList from '$lib/components/mcp/McpWorkspaceAccessList.svelte'
	import { accessIsSet, defaultConnection, workspaceMcpUrl } from '$lib/components/mcp/workspaceAccess'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import {
		McpOauthService,
		UserService,
		type GetMcpOauthServerClientResponse,
		type McpWorkspaceAccess
	} from '$lib/gen'
	import { parseScopeParam } from '$lib/mcpAuth'
	import { sendUserToast } from '$lib/toast'
	import { copyToClipboard } from '$lib/utils'
	import ChevronDown from 'lucide-svelte/icons/chevron-down'
	import ChevronRight from 'lucide-svelte/icons/chevron-right'
	import Copy from 'lucide-svelte/icons/copy'
	import Check from 'lucide-svelte/icons/check'

	// Get OAuth params from URL
	let isGateway = page.url.searchParams.get('gateway') === 'true'
	let workspaceId = $state(page.url.searchParams.get('workspace_id') || '')
	let clientId = page.url.searchParams.get('client_id') || ''
	let redirectUri = page.url.searchParams.get('redirect_uri') || ''
	// The name and redirect URIs come from the client's registration, not from the URL: anyone
	// can link here, and the client picked its own name when it registered itself.
	let client = $state<GetMcpOauthServerClientResponse>()
	let clientLookupFailed = $state(false)
	const clientName = $derived(client?.client_name ?? '')
	const redirectRegistered = $derived(client?.redirect_uris.includes(redirectUri) ?? false)
	McpOauthService.getMcpOauthServerClient({ clientId })
		.then((c) => (client = c))
		.catch((e) => {
			// Logged out: the root layout is already sending the browser to the login page.
			if (e?.status === 401) return
			clientLookupFailed = true
		})
	// What the client asked for seeds the access picker; what is approved is the picker's.
	const parsedScopes = parseScopeParam(page.url.searchParams.get('scope') || 'mcp:all')
	const askedScopes = (parsedScopes ?? []).filter((s) => s.startsWith('mcp:'))
	// Both narrowings at once is a client requesting every scope it was offered, not a choice.
	const requestedScopes =
		askedScopes.includes('mcp:all') &&
		askedScopes.includes('mcp:read_only') &&
		askedScopes.includes('mcp:read_run')
			? askedScopes.filter((s) => s !== 'mcp:read_only' && s !== 'mcp:read_run')
			: askedScopes
	let scopes = $state<string[]>([])
	let access = $state<McpAccess>()
	let oauthState = page.url.searchParams.get('state') || ''
	let codeChallenge = page.url.searchParams.get('code_challenge') || ''
	let codeChallengeMethod = page.url.searchParams.get('code_challenge_method') || ''

	// Defense-in-depth (GHSA-q9xg-f2v2-695g): the backend validates redirect_uris at
	// registration, but this page navigates the browser to `redirectUri`, so reject
	// browser-executable schemes here too — this also neutralizes any client rows
	// registered before the backend fix.
	const DISALLOWED_REDIRECT_SCHEMES = ['javascript:', 'data:', 'vbscript:', 'blob:', 'file:']
	// The code lands on `redirectUri` as a top-level GET, so this instance's own API is no
	// callback either.
	function isOwnApiUrl(url: URL): boolean {
		if (url.origin !== window.location.origin) return false
		try {
			return /^\/+api(\/|$)/i.test(decodeURIComponent(url.pathname))
		} catch {
			return true
		}
	}
	function isSafeRedirectUri(uri: string): boolean {
		try {
			const url = new URL(uri)
			return !DISALLOWED_REDIRECT_SCHEMES.includes(url.protocol.toLowerCase()) && !isOwnApiUrl(url)
		} catch {
			return false
		}
	}
	let redirectUriValid = isSafeRedirectUri(redirectUri)

	// A loopback callback is served by the client on the browser's own machine. When the
	// client runs elsewhere (over SSH, in a remote session), the redirect hits a closed port
	// and the code is only usable if the user pastes the callback URL back into the client,
	// so the page must keep it on screen instead of navigating away from it.
	function isLoopbackUri(uri: string): boolean {
		try {
			const host = new URL(uri).hostname.toLowerCase()
			return (
				host === 'localhost' ||
				host.endsWith('.localhost') ||
				host === '[::1]' ||
				/^127(\.\d{1,3}){3}$/.test(host)
			)
		} catch {
			return false
		}
	}
	const loopbackRedirect = redirectUriValid && isLoopbackUri(redirectUri)
	// Where the code goes. A private-use scheme (vscode://, cursor://) has an opaque origin.
	function redirectDestination(uri: string): string {
		const url = new URL(uri)
		return url.origin !== 'null' ? url.origin : `${url.protocol}//${url.host}`
	}
	const redirectOrigin = redirectUriValid ? redirectDestination(redirectUri) : ''

	let loading = $state(false)
	let success = $state(false)
	let successRedirectUrl = $state('')
	let copied = $state(false)
	async function copyRedirectUrl() {
		copied = await copyToClipboard(successRedirectUrl, false)
	}

	// What the user's role leaves a connection in each of their workspaces.
	let workspaceAccess = $state<McpWorkspaceAccess[]>([])
	let accessLoadFailed = $state(false)
	// Gateway mode: fetch user's workspaces for the picker. One picked workspace binds the
	// token to it; several, or all of them, leave it unbound and its tools name their workspace.
	const workspaces = $derived(workspaceAccess.map((w) => ({ value: w.id, label: w.name })))
	// A superadmin's token reaches only their memberships unless it carries their rights.
	let isSuperAdmin = $state(false)
	let superAdmin = $state(false)
	let pickedWorkspaces = $state<string[]>([])
	let allWorkspaces = $state(false)
	let loadingWorkspaces = $state(false)
	// Each scripts-and-flows-as-tools workspace needs a connection of its own.
	let oneEach = $state(false)
	const grantsWorkspace = $derived(!isGateway || allWorkspaces || pickedWorkspaces.length > 0)
	const coveredIds = $derived(isGateway ? pickedWorkspaces : [workspaceId])
	const coversAll = $derived(isGateway && allWorkspaces)
	const covered = $derived(workspaceAccess.filter((w) => coversAll || coveredIds.includes(w.id)))
	const requestedAccess = mcpAccessOf(requestedScopes)
	// A role that sets the access leaves nothing to choose, but a narrower access the client asked
	// for or the user picked stays in sight.
	const limitHidden = $derived(
		accessIsSet(covered) && requestedAccess === 'full' && access === 'full'
	)
	const unavailable = $derived(
		!coversAll && covered.length > 0 && covered.every((w) => w.access === 'off')
	)
	let limitCollapsed = $state(requestedAccess === 'full')
	function coverDefault() {
		const initial = defaultConnection(workspaceAccess)
		allWorkspaces = initial.all
		pickedWorkspaces = initial.picked
		oneEach = initial.oneEach
	}
	// Selected scripts and flows are listed per workspace, so a selection keeps one of them.
	let beforeSelection: { all: boolean; picked: string[]; held: string | undefined } | undefined
	function setAccess(next: McpAccess | undefined) {
		if (next === 'selected' && access !== 'selected') {
			beforeSelection = access
				? { all: allWorkspaces, picked: pickedWorkspaces, held: pickedWorkspaces[0] }
				: undefined
			allWorkspaces = false
			pickedWorkspaces = pickedWorkspaces.slice(0, 1)
		} else if (access === 'selected' && next !== 'selected') {
			// Back to what was covered, unless the user picked another workspace meanwhile: changing
			// the access never widens the workspaces.
			if (beforeSelection && pickedWorkspaces[0] === beforeSelection.held) {
				allWorkspaces = beforeSelection.all
				pickedWorkspaces = beforeSelection.picked
			} else if (pickedWorkspaces.length === 0) {
				coverDefault()
			}
		}
		access = next
	}
	// The workspace the scope picker browses scripts and flows in.
	const scopeWorkspaceId = $derived(
		isGateway ? (pickedWorkspaces[0] ?? (allWorkspaces ? workspaces[0]?.value : '')) : workspaceId
	)

	async function loadWorkspaceAccess() {
		loadingWorkspaces = true
		try {
			workspaceAccess = await McpOauthService.listMcpWorkspaceAccess({
				superAdmin,
				withCounts: true
			})
			accessLoadFailed = false
		} catch (e) {
			// Logged out: the root layout is already sending the browser to the login page.
			if (e?.status !== 401) accessLoadFailed = true
		} finally {
			loadingWorkspaces = false
		}
	}
	loadWorkspaceAccess().then(() => {
		// A client asking for a selection of scripts and flows is held to one workspace.
		if (requestedAccess === 'selected') {
			pickedWorkspaces = workspaceAccess.length === 1 ? [workspaceAccess[0].id] : []
		} else {
			coverDefault()
		}
	})
	UserService.globalWhoami()
		.then((me) => (isSuperAdmin = me.super_admin))
		.catch(() => {})

	async function setSuperAdmin(on: boolean) {
		superAdmin = on
		await loadWorkspaceAccess()
		const offered = new Set(workspaces.map((w) => w.value))
		pickedWorkspaces = pickedWorkspaces.filter((w) => offered.has(w))
	}

	function onDeny() {
		if (!redirectUriValid || !redirectRegistered) return
		// Redirect to client with error
		const params = new URLSearchParams({
			error: 'access_denied',
			error_description: 'User denied the authorization request'
		})
		if (oauthState) {
			params.set('state', oauthState)
		}
		window.location.href = `${redirectUri}?${params.toString()}`
	}

	async function onApprove() {
		if (!redirectUriValid || !redirectRegistered) return
		if (!grantsWorkspace) {
			sendUserToast('Please select a workspace', true)
			return
		}
		loading = true
		try {
			// Gateway mode uses the gateway approve endpoint with workspace_id in body
			// Workspace mode uses the workspace-scoped approve endpoint
			const approveUrl = isGateway
				? `/api/mcp/gateway/oauth/server/approve`
				: `/api/w/${workspaceId}/mcp/oauth/server/approve`

			const body: Record<string, unknown> = {
				client_id: clientId,
				redirect_uri: redirectUri,
				scope: scopes.join(' '),
				state: oauthState,
				code_challenge: codeChallenge,
				code_challenge_method: codeChallengeMethod,
				super_admin: superAdmin
			}

			// Gateway mode sends the workspaces in the body
			if (isGateway) {
				body.workspace_ids = allWorkspaces ? [] : pickedWorkspaces
				body.all_workspaces = allWorkspaces
			}

			const response = await fetch(approveUrl, {
				method: 'POST',
				body: JSON.stringify(body),
				headers: {
					'Content-Type': 'application/json'
				}
			})
			if (response.ok) {
				const data = await response.json()
				// Include state in redirect if present
				const params = new URLSearchParams({ code: data.code })
				if (data.state) {
					params.set('state', data.state)
				}
				const url = `${redirectUri}?${params.toString()}`
				success = true
				successRedirectUrl = url
				loading = false
				if (!loopbackRedirect) window.location.href = url
			} else {
				const errorData = await response.json().catch(() => null)
				const errorMsg = errorData?.message || `Server returned ${response.status}`
				sendUserToast(`Error: ${errorMsg}`, true)
				loading = false
			}
		} catch (e) {
			sendUserToast('Error approving authorization request', true)
			loading = false
		}
	}
</script>

{#if !redirectUriValid}
	<CenteredModal title="Authorization Request">
		<p class="text-center text-sm text-primary break-all">
			This client's redirect URI {redirectUri} cannot receive the authorization: it must be an
			http(s) or app URL outside this instance's /api path. Register the client with its own
			callback URL.
		</p>
	</CenteredModal>
{:else if clientLookupFailed || (client && !redirectRegistered)}
	<CenteredModal title="Authorization Request">
		<p class="text-center text-sm text-primary">
			Error: unknown client, or a redirect_uri it did not register
		</p>
	</CenteredModal>
{:else if !client}
	<CenteredModal title="Authorization Request">
		<p class="text-center text-sm text-secondary">Loading...</p>
	</CenteredModal>
{:else if !parsedScopes}
	<CenteredModal title="Authorization Request">
		<p class="text-center text-sm text-primary">Error: invalid scope</p>
	</CenteredModal>
{:else if !isGateway && !workspaceId}
	<CenteredModal title="Authorization Request">
		<p class="text-center text-sm text-primary">Error: missing workspace_id</p>
	</CenteredModal>
{:else}
	<CenteredModal title={success ? 'Authorization Approved' : 'Authorization Request'}>
		{#if success}
			<div class="text-center">
				<div class="mb-4 text-green-500">
					<Check class="w-16 h-16 mx-auto" />
				</div>
				<p class="text-sm text-primary mb-4">
					Authorization granted to <span class="font-semibold text-accent">{clientName}</span>.
				</p>
				{#if loopbackRedirect}
					<div class="flex flex-col gap-2 text-left mb-6">
						<p class="text-xs font-semibold text-emphasis">
							{clientName} runs on another machine?
						</p>
						<p class="text-xs text-secondary">
							Copy this and paste it where {clientName} asks for the redirect URL.
						</p>
						<div class="flex flex-row gap-2 items-center">
							<div
								class="grow min-w-0 truncate rounded-md border bg-surface-secondary px-2 h-8 leading-8 text-xs text-primary font-mono"
								title={successRedirectUrl}
							>
								{successRedirectUrl}
							</div>
							<Button
								variant="default"
								unifiedSize="md"
								startIcon={{ icon: copied ? Check : Copy }}
								onClick={copyRedirectUrl}
							>
								{copied ? 'Copied' : 'Copy'}
							</Button>
						</div>
					</div>
					<div class="flex flex-row gap-2 items-center justify-center">
						<p class="text-xs text-secondary">Runs on this computer?</p>
						<Button variant="accent" unifiedSize="md" href={successRedirectUrl}>Continue</Button>
					</div>
				{:else}
					<p class="text-xs text-secondary mb-4">
						You should be redirected automatically. If not, click the link below:
					</p>
					<a href={successRedirectUrl} class="text-xs text-accent hover:underline break-all">
						{successRedirectUrl}
					</a>
				{/if}
			</div>
		{:else}
			<p class="text-center text-sm text-primary mb-2">
				<span class="font-semibold text-accent">{clientName}</span>
				<Badge color="yellow" small>Unverified app</Badge>
				is requesting access to
				{#if isGateway}
					your Windmill workspaces.
				{:else}
					your
					<span class="font-semibold text-accent">{workspaceId}</span>
					workspace.
				{/if}
			</p>
			<p class="text-center text-xs text-secondary mb-2">
				After you approve, the sign-in is sent to
				<span class="font-mono font-semibold text-emphasis break-all">{redirectOrigin}</span
				>{#if loopbackRedirect}, an address on this computer{/if}.
			</p>
			<p class="text-center text-2xs text-tertiary mb-6">
				The app registered itself under this name, and Windmill has not checked who runs it. Approve
				only if you started this sign-in and you recognize the address above.
			</p>

			{#if isGateway}
				<div class="mb-6 flex flex-col gap-2">
					<p class="text-xs font-semibold text-emphasis">
						{access === 'selected'
							? 'Workspace of its scripts and flows:'
							: 'Workspaces it may work in:'}
					</p>
					{#if loadingWorkspaces}
						<p class="text-xs text-secondary">Loading workspaces...</p>
					{:else if access === 'selected'}
						<Select
							items={workspaces}
							bind:value={() => pickedWorkspaces[0], (v) => (pickedWorkspaces = v ? [v] : [])}
							placeholder="Choose a workspace"
						/>
					{:else}
						<Toggle
							bind:checked={allWorkspaces}
							options={{
								right: superAdmin
									? 'All workspaces, including ones created later'
									: 'All my workspaces, including ones I join later'
							}}
							size="xs"
						/>
						{#if accessLoadFailed}
							<p class="text-xs text-red-600 dark:text-red-400">
								Your workspaces could not be loaded. Reload this page.
							</p>
						{:else if workspaces.length === 0 && !allWorkspaces}
							<p class="text-xs text-secondary">
								You are not in any workspace yet. Turn this on to give it the ones you join later.
							</p>
						{:else if !allWorkspaces}
							<MultiSelect
								items={workspaces}
								bind:value={pickedWorkspaces}
								placeholder="Choose workspaces"
								reorderable={false}
							/>
						{/if}
					{/if}
					{#if oneEach && access !== 'selected' && !allWorkspaces && pickedWorkspaces.length === 1}
						<Alert type="info" size="xs" title="One workspace per connection">
							Scripts and flows as tools are offered one workspace at a time. This connection covers
							the one selected above. To use another, connect to its own URL:
							<ul class="flex flex-col gap-1 mt-1">
								{#each workspaceAccess.filter((w) => w.access === 'runnables' && !pickedWorkspaces.includes(w.id)) as w (w.id)}
									<li><ClipboardPanel title={w.name} content={workspaceMcpUrl(w.id)} size="sm" /></li>
								{/each}
							</ul>
						</Alert>
					{/if}
					{#if isSuperAdmin && !superAdmin && (access === 'selected' || !allWorkspaces)}
						<p class="text-xs text-tertiary">
							Showing workspaces you are a member of. Superadmin rights opens the rest.
						</p>
					{/if}
				</div>
			{/if}

			{#if accessLoadFailed && !isGateway}
				<p class="mb-6 text-xs text-red-600 dark:text-red-400">
					Your access could not be loaded. Reload this page.
				</p>
			{/if}

			{#if access}
				<div class="mb-6">
					<McpWorkspaceAccessList
						workspaces={workspaceAccess}
						covered={coveredIds}
						all={coversAll}
						{access}
					/>
				</div>
			{/if}

			{#if isSuperAdmin}
				<div class="mb-6">
					<Toggle
						bind:checked={() => superAdmin, setSuperAdmin}
						disabled={loadingWorkspaces}
						options={{
							right: 'Superadmin rights',
							rightTooltip:
								'The token carries your superadmin rights: admin in every workspace of the instance, including ones you are not a member of.'
						}}
						size="xs"
					/>
				</div>
			{/if}

			<div class="mb-6 flex flex-col items-start" class:hidden={limitHidden}>
				<Button
					variant="subtle"
					unifiedSize="sm"
					btnClasses="mb-2 w-fit"
					startIcon={{ icon: limitCollapsed ? ChevronRight : ChevronDown }}
					disabled={loadingWorkspaces}
					aria-expanded={!limitCollapsed}
					onClick={() => (limitCollapsed = !limitCollapsed)}
				>
					Limit access
				</Button>
				<!-- Hidden rather than unmounted: the picker writes the scopes to approve. -->
				<div class:hidden={limitCollapsed || loadingWorkspaces}>
					<McpAccessPicker
						workspaceId={scopeWorkspaceId ?? ''}
						initialScopes={requestedScopes}
						fullLabel="No extra limit"
						bind:scopes
						bind:access={() => access, setAccess}
					/>
				</div>
			</div>

			<div class="flex flex-row justify-around gap-x-4">
				<Button variant="default" unifiedSize="lg" disabled={loading} onClick={onDeny}>Deny</Button>
				<Button
					variant="accent"
					unifiedSize="lg"
					disabled={loading ||
						loadingWorkspaces ||
						accessLoadFailed ||
						!grantsWorkspace ||
						unavailable ||
						scopes.length === 0}
					{loading}
					onClick={onApprove}>Approve</Button
				>
			</div>
		{/if}
	</CenteredModal>
{/if}
