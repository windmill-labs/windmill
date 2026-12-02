<!-- `@(root)` skips the (logged) layout on purpose: that layout renders nothing but
     "Loading user..." until `$userStore` is set, and `$userStore` is only ever filled in
     for a chosen workspace. An MCP client sends the browser straight here after login, so
     in gateway mode there is no workspace yet — picking one is what this page is for. -->
<script lang="ts">
	import { page } from '$app/state'
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { Badge, Button } from '$lib/components/common'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import Popover from '$lib/components/Popover.svelte'
	import McpAccessPicker, {
		ACCESS_HINTS,
		ACCESS_SCOPES,
		MCP_SESSION,
		RUNNABLES_AS_TOOLS,
		mcpAccessOf,
		type McpAccess
	} from '$lib/components/mcp/McpAccessPicker.svelte'
	import McpToolList from '$lib/components/mcp/McpToolList.svelte'
	import { toolset } from '$lib/components/mcp/toolsets.svelte'
	import {
		accessLabel,
		defaultConnection,
		givesAnything,
		restriction,
		servedOn,
		toolsetLevel,
		workspaceMcpUrl
	} from '$lib/components/mcp/workspaceAccess'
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
	import Pencil from 'lucide-svelte/icons/pencil'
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
	const requestedAccess = mcpAccessOf(requestedScopes)
	// What the client asked for, until the user edits the access in the dialog.
	let access = $state<McpAccess>(requestedAccess)
	let scopes = $state<string[]>(
		requestedAccess === 'selected'
			? [
					...requestedScopes.filter((s) => s !== RUNNABLES_AS_TOOLS && s !== MCP_SESSION),
					RUNNABLES_AS_TOOLS
				]
			: ACCESS_SCOPES[requestedAccess]
	)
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
	const isTools = (w: McpWorkspaceAccess) => w.access === 'runnables'
	// Every workspace gives scripts and flows as tools, so a connection serves one of them, whatever
	// "All my workspaces" was left at.
	const toolsOnly = $derived(
		isGateway &&
			workspaceAccess.some(isTools) &&
			workspaceAccess.every((w) => isTools(w) || w.access === 'off')
	)
	const coversAll = $derived(isGateway && allWorkspaces && !toolsOnly)
	const grantsWorkspace = $derived(!isGateway || coversAll || pickedWorkspaces.length > 0)
	const coveredIds = $derived(isGateway ? pickedWorkspaces : [workspaceId])
	const covered = $derived(workspaceAccess.filter((w) => coversAll || coveredIds.includes(w.id)))
	const served = $derived(servedOn(covered, coversAll, access))
	const unavailable = $derived(
		!coversAll && served.length > 0 && served.every((w) => !givesAnything(w, access))
	)
	// A workspace set to tools is picked only on its own, through "Connect it only".
	const pickable = $derived(
		workspaceAccess.filter((w) => !isTools(w)).map((w) => ({ value: w.id, label: w.name }))
	)
	const toolsAlone = $derived(
		isGateway && !toolsOnly && !allWorkspaces && covered.length === 1 && isTools(covered[0])
	)
	const leftOut = $derived(
		isGateway && !toolsOnly && access !== 'selected' && access !== 'read'
			? workspaceAccess.filter((w) => isTools(w) && !served.includes(w))
			: []
	)
	// Served workspaces grouped by what they get, so a role's access reads once per level.
	const groups = $derived.by(() => {
		const byLabel = new Map<string, McpWorkspaceAccess[]>()
		for (const w of served) {
			const key = `${accessLabel(w, access)}\n${restriction(w, access) ?? ''}`
			byLabel.set(key, [...(byLabel.get(key) ?? []), w])
		}
		return [...byLabel].map(([key, ws]) => {
			const label = accessLabel(ws[0], access)
			const level = toolsetLevel(ws[0], access)
			const hint =
				!givesAnything(ws[0], access)
					? 'Nothing the client can use there with this access.'
					: isTools(ws[0])
						? 'The scripts and flows your role offers, each as its own tool, and nothing else.'
						: ACCESS_HINTS[level ?? access]
			return {
				key,
				label,
				ws,
				level,
				restricted: restriction(ws[0], access),
				hint: ws.every((w) => w.limited) ? `${hint} Set by your role.` : hint
			}
		})
	})
	// A role limit settles the access; a narrower one the client asked for stays editable.
	const editable = $derived(served.every((w) => !w.limited) || access !== 'full')
	let shownTools = $state<string[]>([])
	let showUrls = $state(false)
	function coverDefault() {
		const initial = defaultConnection(workspaceAccess)
		allWorkspaces = initial.all
		pickedWorkspaces = initial.picked
	}
	function connectOnly(id: string) {
		allWorkspaces = false
		pickedWorkspaces = [id]
	}

	// The access dialog edits the page's own state; closing it any way but Done puts it back.
	let editing = $state(false)
	let beforeEdit:
		| { access: McpAccess; scopes: string[]; all: boolean; picked: string[] }
		| undefined
	function openEdit() {
		beforeEdit = { access, scopes, all: allWorkspaces, picked: pickedWorkspaces }
		editing = true
	}
	function closeEdit(keep: boolean) {
		if (!keep && beforeEdit) {
			;({ access, scopes } = beforeEdit)
			allWorkspaces = beforeEdit.all
			pickedWorkspaces = beforeEdit.picked
		}
		beforeEdit = undefined
		editing = false
	}
	const selectionMissing = $derived(
		access === 'selected' &&
			((isGateway && pickedWorkspaces.length === 0) ||
				scopes.every((s) => s === RUNNABLES_AS_TOOLS))
	)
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
				body.workspace_ids = coversAll ? [] : pickedWorkspaces
				body.all_workspaces = coversAll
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
			This client's redirect URI {redirectUri} cannot receive the authorization: it must be an http(s)
			or app URL outside this instance's /api path. Register the client with its own callback URL.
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
						{access === 'selected' || toolsOnly || toolsAlone ? 'Workspace' : 'Workspaces'}
					</p>
					{#if loadingWorkspaces}
						<p class="text-xs text-secondary">Loading workspaces...</p>
					{:else if accessLoadFailed}
						<p class="text-xs text-red-600 dark:text-red-400">
							Your workspaces could not be loaded. Reload this page.
						</p>
					{:else if access === 'selected'}
						<p class="text-xs text-primary">
							{pickedWorkspaces[0] ?? 'None yet'}
						</p>
						<p class="text-2xs text-secondary">
							The workspace of its scripts and flows. Change it with the access.
						</p>
					{:else if toolsOnly}
						<Select
							items={workspaceAccess.filter(isTools).map((w) => ({ value: w.id, label: w.name }))}
							bind:value={
								() => pickedWorkspaces[0],
								(v) => {
									allWorkspaces = false
									pickedWorkspaces = v ? [v] : []
								}
							}
							placeholder="Choose a workspace"
						/>
						<p class="text-2xs text-secondary">
							Your role gives scripts and flows as tools, one workspace per connection. For another,
							sign in again and choose it here, or add its URL to your client.
						</p>
						<Button
							variant="subtle"
							unifiedSize="xs"
							btnClasses="w-fit"
							aria-expanded={showUrls}
							onClick={() => (showUrls = !showUrls)}
						>
							{showUrls ? 'Hide workspace URLs' : 'Show workspace URLs'}
						</Button>
						{#if showUrls}
							{#each workspaceAccess.filter((w) => isTools(w) && !pickedWorkspaces.includes(w.id)) as w (w.id)}
								<ClipboardPanel title={w.name} content={workspaceMcpUrl(w.id)} size="sm" />
							{/each}
						{/if}
					{:else if toolsAlone}
						<p class="text-xs text-primary">{covered[0].name} only</p>
						<Button variant="subtle" unifiedSize="xs" btnClasses="w-fit" onClick={coverDefault}>
							Back to my other workspaces
						</Button>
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
						{#if workspaces.length === 0 && !allWorkspaces}
							<p class="text-xs text-secondary">
								You are not in any workspace yet. Turn this on to give it the ones you join later.
							</p>
						{:else if !allWorkspaces}
							<MultiSelect
								items={pickable}
								bind:value={pickedWorkspaces}
								placeholder="Choose workspaces"
								reorderable={false}
							/>
							{#if pickedWorkspaces.length === 0}
								<p class="text-2xs text-secondary">Choose at least one workspace.</p>
							{/if}
						{/if}
					{/if}
					{#if isSuperAdmin && !superAdmin && !allWorkspaces}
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

			{#snippet pen()}
				{#if editable}
					<Button
						variant="subtle"
						unifiedSize="xs"
						iconOnly
						startIcon={{ icon: Pencil }}
						aria-label="Edit access"
						title="Edit access"
						disabled={loadingWorkspaces}
						onClick={openEdit}
					/>
				{/if}
			{/snippet}
			{#snippet accessRow(group: (typeof groups)[number], named: boolean)}
				{@const open = shownTools.includes(group.key)}
				<div class="flex flex-col gap-1">
					<div class="flex flex-wrap items-center gap-x-1.5">
						<span class="text-xs text-primary">
							{#if named}
								<span class="font-semibold text-emphasis">{group.label}</span> in
								{group.ws.map((w) => w.name).join(', ')}
							{:else}
								{group.label}
							{/if}
						</span>
						{#if group.restricted}
							<Popover notClickable>
								{#snippet text()}
									<div class="text-xs max-w-xs">{group.restricted}</div>
								{/snippet}
								<Badge color="gray" small>Restricted</Badge>
							</Popover>
						{/if}
						<Tooltip small>{group.hint}</Tooltip>
						{#if !named}{@render pen()}{/if}
						{#if group.level}
							{@const tools = open ? toolset(group.level) : undefined}
							<Button
								variant="subtle"
								unifiedSize="xs"
								btnClasses="ml-auto"
								aria-expanded={open}
								onClick={() =>
									(shownTools = open
										? shownTools.filter((l) => l !== group.key)
										: [...shownTools, group.key])}
							>
								{open ? 'Hide tools' : 'Show tools'}
							</Button>
							{#if open}
								<div class="basis-full"><McpToolList {tools} /></div>
							{/if}
						{/if}
					</div>
				</div>
			{/snippet}

			{#if !loadingWorkspaces && (groups.length > 0 || access === 'selected')}
				<div class="mb-6 flex flex-col gap-1">
					<div class="flex items-center gap-1.5">
						<p class="text-xs font-semibold text-emphasis">Access</p>
						{#if groups.length !== 1}{@render pen()}{/if}
					</div>
					{#if groups.length === 1}
						{@render accessRow(groups[0], false)}
					{:else if groups.length > 1}
						<div class="flex flex-col divide-y rounded-md border">
							{#each groups as group (group.key)}
								<div class="px-2 py-1.5">{@render accessRow(group, true)}</div>
							{/each}
						</div>
					{:else}
						<p class="text-xs text-primary">
							Scripts and flows as tools. Choose the workspace and its scripts and flows.
						</p>
					{/if}
				</div>
			{/if}

			{#if leftOut.length > 0}
				{@const one = leftOut.length === 1}
				<div class="mb-6 flex flex-col gap-2 rounded-md border bg-surface-secondary p-3">
					<p class="text-xs text-emphasis">
						{one ? 'Workspace' : 'Workspaces'}
						<span class="font-semibold">{leftOut.map((w) => w.name).join(', ')}</span>
						{one ? 'connects on its own' : 'connect on their own'}
					</p>
					<p class="text-xs text-primary">
						Your role gives scripts and flows as tools there, which need a connection covering {one
							? 'that workspace'
							: 'one workspace'} alone. Either:
					</p>
					{#each leftOut as w (w.id)}
						<div class="flex flex-col gap-2">
							{#if !one}
								<p class="text-xs font-semibold text-emphasis">{w.name}</p>
							{/if}
							<div class="flex flex-col gap-1">
								<p class="text-2xs text-secondary">
									Add this URL to your AI client as another connection
								</p>
								<ClipboardPanel content={workspaceMcpUrl(w.id)} size="sm" />
							</div>
							<div class="flex items-center gap-2 text-2xs text-secondary">
								<div class="grow border-t"></div>
								or
								<div class="grow border-t"></div>
							</div>
							<div class="flex flex-col gap-1">
								<p class="text-2xs text-secondary">
									Connect only this workspace here, in place of the others
								</p>
								<Button
									variant="default"
									unifiedSize="sm"
									btnClasses="w-fit"
									onClick={() => connectOnly(w.id)}
								>
									Connect {w.name} only
								</Button>
							</div>
						</div>
					{/each}
				</div>
			{/if}

			<Modal
				title="Edit access"
				enterConfirms={false}
				bind:open={() => editing, (v) => (v ? (editing = true) : closeEdit(false))}
			>
				<McpAccessPicker
					workspaceId={scopeWorkspaceId ?? ''}
					initialScopes={scopes}
					bind:scopes
					bind:access={() => access, setAccess}
				>
					{#snippet afterAccess()}
						{#if access === 'selected' && isGateway}
							<div class="flex flex-col gap-1">
								<span class="text-xs font-semibold text-emphasis">Workspace</span>
								<Select
									items={pickable}
									bind:value={() => pickedWorkspaces[0], (v) => (pickedWorkspaces = v ? [v] : [])}
									placeholder="Choose a workspace"
								/>
							</div>
						{/if}
					{/snippet}
				</McpAccessPicker>
				{#snippet actions()}
					<Button
						variant="accent"
						unifiedSize="sm"
						disabled={selectionMissing}
						onClick={() => closeEdit(true)}
					>
						Done
					</Button>
				{/snippet}
			</Modal>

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
						(isGateway && !coversAll && served.length === 0) ||
						selectionMissing ||
						scopes.length === 0}
					{loading}
					onClick={onApprove}>Approve</Button
				>
			</div>
		{/if}
	</CenteredModal>
{/if}
