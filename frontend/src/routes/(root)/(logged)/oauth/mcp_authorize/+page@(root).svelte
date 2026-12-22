<!-- `@(root)` skips the (logged) layout on purpose: that layout renders nothing but
     "Loading user..." until `$userStore` is set, and `$userStore` is only ever filled in
     for a chosen workspace. An MCP client sends the browser straight here after login, so
     in gateway mode there is no workspace yet — picking one is what this page is for. -->
<script lang="ts">
	import { page } from '$app/state'
	import CenteredModal from '$lib/components/CenteredModal.svelte'
	import { Alert, Badge, Button, RadioCard } from '$lib/components/common'
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import MultiSelect from '$lib/components/select/MultiSelect.svelte'
	import Select from '$lib/components/select/Select.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import McpAccessPicker, {
		ACCESS_SCOPES,
		MCP_SESSION,
		RUNNABLES_AS_TOOLS,
		mcpAccessOf,
		type McpAccess
	} from '$lib/components/mcp/McpAccessPicker.svelte'
	import McpAccessSection from '$lib/components/mcp/McpAccessSection.svelte'
	import McpNotIncludedCard from '$lib/components/mcp/McpNotIncludedCard.svelte'
	import AdminRelianceNotice from '$lib/components/settings/AdminRelianceNotice.svelte'
	import McpAccessLine from '$lib/components/mcp/McpAccessLine.svelte'
	import McpToolsModal from '$lib/components/mcp/McpToolsModal.svelte'
	import {
		getMcpToolset,
		previewMcpToolsetTools,
		type McpToolset
	} from '$lib/components/mcp/mcpToolsetApi'
	import type { ToolsetEntry, ToolsetLevel } from '$lib/components/mcp/toolsets.svelte'
	import {
		ACCESS_HINTS,
		defaultConnection,
		connectionLevel,
		givesAnything,
		RANK,
		servedOn
	} from '$lib/components/mcp/workspaceAccess'
	import {
		McpOauthService,
		UserService,
		type GetMcpOauthServerClientResponse,
		type McpWorkspaceAccess
	} from '$lib/gen'
	import { apiPath } from '$lib/apiPathParams'
	import { parseScopeParam } from '$lib/mcpAuth'
	import { sendUserToast } from '$lib/toast'
	import { copyToClipboard } from '$lib/utils'
	import Pencil from 'lucide-svelte/icons/pencil'
	import Copy from 'lucide-svelte/icons/copy'
	import Wrench from 'lucide-svelte/icons/wrench'
	import Check from 'lucide-svelte/icons/check'

	// Get OAuth params from URL
	let isGateway = page.url.searchParams.get('gateway') === 'true'
	let workspaceId = $state(page.url.searchParams.get('workspace_id') || '')
	let resourceParam = page.url.searchParams.get('resource') || ''
	// The one MCP server this sign-in is for, named by the URL the client connects to.
	const toolsetPath = (() => {
		if (isGateway || !workspaceId || !resourceParam) return ''
		const match = resourceParam.match(/\/api\/mcp\/w\/([^/]+)\/mcp\/(.+)$/)
		if (!match) return ''
		let decodedWs = ''
		let decodedPath = ''
		try {
			decodedWs = decodeURIComponent(match[1])
			decodedPath = decodeURIComponent(match[2]).replace(/^\/+/, '')
		} catch {
			return ''
		}
		if (decodedWs !== workspaceId) return ''
		// The path goes into a space-separated scope, so a crafted `resource` must not add any to it.
		if (
			!/^(?:u|g|f)\/[^\s,:?*]+$/.test(decodedPath) ||
			decodedPath.split('/').some((seg) => seg === '' || seg === '.' || seg === '..')
		) {
			return ''
		}
		return decodedPath
	})()
	// A scope holds printable ASCII only, and the server decodes nothing but non-ASCII bytes in it.
	const toolsetScopePath = toolsetPath.replace(/[^\x20-\x7e]+/g, encodeURIComponent)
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
	const requestedAccess = toolsetPath ? 'full' : mcpAccessOf(requestedScopes)
	// What the client asked for, until the user picks another access.
	let access = $state<McpAccess>(requestedAccess)
	let scopes = $state<string[]>(
		toolsetPath
			? [`mcp:toolset:${toolsetScopePath}`]
			: requestedAccess === 'selected'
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
	// Off, the token acts as a regular member where the user is admin, as the token form's.
	let admin = $state(false)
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
	const bound = $derived(!coversAll && covered.length === 1 ? covered[0] : undefined)
	const unavailable = $derived(
		!coversAll && served.length > 0 && served.every((w) => !givesAnything(w, access))
	)
	// A workspace set to tools is picked only on its own, through "Connect it only".
	const pickable = $derived(
		workspaceAccess.filter((w) => !isTools(w)).map((w) => ({ value: w.id, label: w.name }))
	)
	// A selection covers one workspace, so a tools workspace can be picked for it too.
	const selectable = $derived(
		workspaceAccess
			.filter((w) => givesAnything(w, 'selected'))
			.map((w) => ({ value: w.id, label: w.name }))
	)
	// Admin rights are offered where the user is admin of a covered workspace.
	const adminSomewhere = $derived(covered.some((w) => w.admin))
	const toolsAlone = $derived(
		isGateway && !toolsOnly && !allWorkspaces && covered.length === 1 && isTools(covered[0])
	)
	const leftOut = $derived(
		isGateway && access !== 'selected'
			? workspaceAccess.filter((w) => isTools(w) && !served.includes(w))
			: []
	)
	const shown = $derived(connectionLevel(served, access))
	// The levels offered: the highest the client asked for and the workspaces give, and those below.
	const ceiling = $derived(connectionLevel(served, requestedAccess).level)
	const LEVELS: { value: ToolsetLevel; label: string }[] = [
		{ value: 'full', label: 'Build and run' },
		{ value: 'read_run', label: 'Read and run' },
		{ value: 'read', label: 'Read only' }
	]
	const levels = $derived.by(() => {
		// Nothing served yet: the choice stays up while the user picks workspaces.
		const top = served.length === 0 && requestedAccess !== 'selected' ? requestedAccess : ceiling
		return top ? LEVELS.filter((l) => RANK[l.value] <= RANK[top]) : []
	})
	function pickLevel(level: ToolsetLevel) {
		access = level
		scopes = ACCESS_SCOPES[level]
	}
	// A connection bound to a workspace whose role offers scripts and flows as tools lists those.
	const runnablesHere = $derived(
		bound && isTools(bound) && access !== 'selected' && givesAnything(bound, access)
			? bound.id
			: undefined
	)
	function coverDefault() {
		const initial = defaultConnection(workspaceAccess)
		allWorkspaces = initial.all
		pickedWorkspaces = initial.picked
	}
	function connectOnly(id: string) {
		allWorkspaces = false
		pickedWorkspaces = [id]
	}

	// Only a client asking for a selection of scripts and flows gets the access dialog, to change it.
	// It edits the page's own state; closing it any way but Done puts it back.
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
		if (!next) return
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
				admin,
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
	let email = $state('')
	UserService.globalWhoami()
		.then((me) => {
			isSuperAdmin = me.super_admin
			email = me.email
		})
		.catch(() => {})

	let server = $state<McpToolset>()
	let serverError = $state<'missing' | 'failed'>()
	let serverLoading = $state(false)
	async function loadServer() {
		serverLoading = true
		serverError = undefined
		try {
			server = await getMcpToolset(workspaceId, toolsetPath)
		} catch (e) {
			// Logged out: the root layout is already sending the browser to the login page.
			if (e?.status !== 401) serverError = e?.status === 404 ? 'missing' : 'failed'
		} finally {
			serverLoading = false
		}
	}
	if (toolsetPath) loadServer()
	const serverName = $derived(server?.summary || toolsetPath)
	const serverBlocked = $derived.by(() => {
		if (serverError === 'missing') {
			return {
				title: 'This MCP server is not available',
				text: 'It does not exist, or it is not shared with you. Ask a workspace admin for access, then check again.'
			}
		}
		if (serverError) {
			return {
				title: 'This MCP server could not be loaded',
				text: 'Check again in a moment.'
			}
		}
		if (server && !server.enabled) {
			return {
				title: 'This MCP server is disabled',
				text: `Ask ${server.edited_by} or a workspace admin to enable it, then check again.`
			}
		}
		return undefined
	})
	async function checkAgain() {
		await Promise.all([loadServer(), loadWorkspaceAccess()])
	}

	let serverToolsOpen = $state(false)
	let serverToolsLoading = $state(false)
	let serverTools = $state<ToolsetEntry[]>([])
	async function showServerTools() {
		if (!server) return
		serverToolsLoading = true
		try {
			serverTools = await previewMcpToolsetTools(workspaceId, server.scripts, server.flows)
			serverToolsOpen = true
		} catch (e) {
			sendUserToast(`Could not load tools: ${e?.body ?? e}`, true)
		} finally {
			serverToolsLoading = false
		}
	}

	async function setAdmin(on: boolean) {
		admin = on
		await loadWorkspaceAccess()
	}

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
				: apiPath`/api/w/${workspaceId}/mcp/oauth/server/approve`

			const body: Record<string, unknown> = {
				client_id: clientId,
				redirect_uri: redirectUri,
				scope: scopes.join(' '),
				state: oauthState,
				code_challenge: codeChallenge,
				code_challenge_method: codeChallengeMethod,
				super_admin: superAdmin,
				admin: admin || superAdmin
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
	<CenteredModal title="Connect to Windmill">
		<p class="text-center text-sm text-primary break-all">
			This client's redirect URI {redirectUri} cannot receive the authorization: it must be an http(s)
			or app URL outside this instance's /api path. Register the client with its own callback URL.
		</p>
	</CenteredModal>
{:else if clientLookupFailed || (client && !redirectRegistered)}
	<CenteredModal title="Connect to Windmill">
		<p class="text-center text-sm text-primary">
			Error: unknown client, or a redirect_uri it did not register
		</p>
	</CenteredModal>
{:else if !client}
	<CenteredModal title="Connect to Windmill">
		<p class="text-center text-sm text-secondary">Loading...</p>
	</CenteredModal>
{:else if !parsedScopes}
	<CenteredModal title="Connect to Windmill">
		<p class="text-center text-sm text-primary">Error: invalid scope</p>
	</CenteredModal>
{:else if !isGateway && !workspaceId}
	<CenteredModal title="Connect to Windmill">
		<p class="text-center text-sm text-primary">Error: missing workspace_id</p>
	</CenteredModal>
{:else}
	<CenteredModal
		title={success
			? 'Authorization approved'
			: `Connect to ${toolsetPath ? serverName : 'Windmill'}`}
	>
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
			<p class="text-sm text-primary mb-6">
				<span class="font-semibold text-emphasis">{clientName}</span>
				<Tooltip class="align-middle">
					<Badge color="yellow" small>Unverified app</Badge>
					{#snippet text()}
						The app registered itself under this name, and Windmill has not checked who runs it.
					{/snippet}
				</Tooltip>
				wants to connect to
				{#if toolsetPath}
					an MCP server
				{:else if isGateway}
					Windmill
				{:else}
					<span class="font-semibold text-emphasis">{workspaceId}</span>
				{/if}
				as you{#if email}, <span class="font-semibold text-emphasis break-words">{email}</span
					>{/if}.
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
							Your role lets you connect scripts and flows as tools, one workspace per connection.
						</p>
					{:else if toolsAlone}
						<div class="flex items-center gap-1.5">
							<p class="text-xs text-primary">{covered[0].name}</p>
							<Button
								variant="subtle"
								unifiedSize="xs"
								iconOnly
								startIcon={{ icon: Pencil }}
								aria-label="Change workspaces"
								title="Change workspaces"
								onClick={coverDefault}
							/>
						</div>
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
							Showing workspaces you are a member of. Turn on superadmin rights below for the rest.
						</p>
					{/if}
					{#if leftOut.length > 0}
						<McpNotIncludedCard
							workspaces={leftOut}
							onTheirOwn={toolsOnly}
							readOnly={access === 'read'}
							showUrl
							onSelect={connectOnly}
						/>
					{/if}
				</div>
			{/if}

			{#if accessLoadFailed && !isGateway}
				<p class="mb-6 text-xs text-red-600 dark:text-red-400">
					Your access could not be loaded. Reload this page.
				</p>
			{/if}

			{#snippet pen()}
				{#if requestedAccess === 'selected'}
					<Button
						variant="subtle"
						unifiedSize="xs"
						iconOnly
						startIcon={{ icon: Pencil }}
						aria-label="Change access"
						title="Change access"
						disabled={loadingWorkspaces}
						onClick={openEdit}
					/>
				{/if}
			{/snippet}
			{#if toolsetPath}
				<div class="mb-6 flex flex-col gap-3">
					{#if server}
						<div class="flex flex-col gap-2 rounded-md border border-light bg-surface-tertiary p-3">
							<div class="flex items-start justify-between gap-2">
								<div class="flex min-w-0 flex-col gap-0.5">
									<div class="flex items-center gap-2 text-xs font-semibold text-emphasis">
										<span class="break-words min-w-0">{serverName}</span>
										{#if !server.enabled}<Badge small>Disabled</Badge>{/if}
									</div>
									{#if server.summary}
										<span class="text-2xs text-secondary font-mono break-all">{toolsetPath}</span>
									{/if}
									<span class="text-2xs text-secondary">
										In {workspaceId}, last edited by {server.edited_by}
									</span>
								</div>
								{#if !serverBlocked}
									<Button
										variant="subtle"
										unifiedSize="2xs"
										startIcon={{ icon: Wrench }}
										loading={serverToolsLoading}
										onClick={showServerTools}
									>
										Show tools
									</Button>
								{/if}
							</div>
							{#if !serverBlocked}
								<p class="text-xs text-primary">
									{clientName} can run this server's scripts and flows, including ones added later. Nothing
									else in Windmill.
								</p>
							{/if}
						</div>
					{:else if serverLoading}
						<p class="text-xs text-secondary">Loading MCP server...</p>
					{/if}
					{#if serverBlocked}
						<Alert type="warning" title={serverBlocked.title} size="xs">{serverBlocked.text}</Alert>
					{/if}
				</div>
			{:else if requestedAccess !== 'selected' && levels.length > 1 && !toolsOnly && !accessLoadFailed}
				<div class="mb-6">
					<McpAccessSection title="What it can do" tools={{ level: shown.level }}>
						<div class="flex flex-col gap-2" role="radiogroup" aria-label="What it can do">
							{#each levels as l (l.value)}
								<RadioCard
									label={l.label}
									description={ACCESS_HINTS[l.value]}
									selected={(shown.level ?? access) === l.value}
									disabled={loadingWorkspaces}
									onSelect={() => pickLevel(l.value)}
								/>
							{/each}
						</div>
						<McpAccessLine workspaces={served} {access} />
					</McpAccessSection>
				</div>
			{:else if !loadingWorkspaces && (served.length > 0 || access === 'selected')}
				<div class="mb-6">
					<McpAccessSection
						title="What it can do"
						tools={{ level: shown.level, workspace: runnablesHere }}
					>
						{#if served.length > 0}
							<McpAccessLine labelled workspaces={served} {access} edit={pen} />
						{:else}
							<div class="flex items-center gap-1.5">
								<p class="text-xs text-primary">
									Scripts and flows as tools. Choose the workspace and its scripts and flows.
								</p>
								{@render pen()}
							</div>
						{/if}
					</McpAccessSection>
				</div>
			{/if}

			{#if (adminSomewhere || isSuperAdmin) && !serverBlocked}
				<div class="mb-6 flex flex-col gap-1">
					<CollapseLink
						text={`Admin rights: ${superAdmin ? 'superadmin' : admin ? 'on' : 'off'}`}
						class="text-secondary"
					>
						<div class="flex flex-col gap-1">
							{#if superAdmin}
								<Toggle
									checked
									disabled
									options={{
										right: 'Workspace admin rights',
										rightTooltip:
											'Included in superadmin rights: the token is admin in every workspace it reaches.'
									}}
									size="xs"
								/>
							{:else if adminSomewhere}
								<Toggle
									bind:checked={() => admin, setAdmin}
									disabled={loadingWorkspaces}
									options={{
										right: 'Workspace admin rights',
										rightTooltip:
											'The client gets your admin rights in the workspaces where you are admin. Off, it acts as a regular member there.'
									}}
									size="xs"
								/>
							{/if}
							{#if isSuperAdmin}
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
							{/if}
						</div>
					</CollapseLink>
					{#if adminSomewhere && !admin && !superAdmin}
						<AdminRelianceNotice
							noun="connection"
							workspaceIds={coversAll ? undefined : coveredIds}
							{scopes}
							readOnly={access === 'read'}
						/>
					{/if}
				</div>
			{/if}

			<Modal
				title="Change access"
				enterConfirms={false}
				bind:open={() => editing, (v) => (v ? (editing = true) : closeEdit(false))}
			>
				<McpAccessPicker
					workspaceId={scopeWorkspaceId ?? ''}
					initialScopes={scopes}
					bind:scopes
					bind:access={() => access, setAccess}
				>
					{#snippet belowAccess()}
						{#if !bound && access === 'read_run'}
							<p class="text-2xs text-secondary">
								In each workspace, the client can do at most what your role allows there.
							</p>
						{/if}
					{/snippet}
					{#snippet afterAccess()}
						{#if access === 'selected' && isGateway}
							<div class="flex flex-col gap-1">
								<span class="text-xs font-semibold text-emphasis">Workspace</span>
								<Select
									items={selectable}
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

			{#if toolsetPath}
				<McpToolsModal
					bind:open={serverToolsOpen}
					entries={serverTools}
					description={`The scripts and flows of ${serverName} that you can run, one tool each.${
						adminSomewhere && !admin && !superAdmin
							? ' With admin rights off, the client may get fewer.'
							: ''
					}`}
				/>
			{/if}

			{#if serverBlocked}
				<div class="grid grid-cols-2 gap-2">
					<Button variant="default" unifiedSize="lg" onClick={onDeny}>Cancel sign-in</Button>
					<Button
						variant="accent"
						unifiedSize="lg"
						loading={serverLoading || loadingWorkspaces}
						onClick={checkAgain}>Check again</Button
					>
				</div>
			{:else}
				<p class="text-xs text-secondary mb-4">
					The sign-in goes to
					<span class="font-mono font-semibold text-emphasis break-all">{redirectOrigin}</span
					>{#if loopbackRedirect}, on this computer{/if}. Approve only if you started it{#if !loopbackRedirect}{' '}and
						recognize this address{/if}.
				</p>
				<div class="grid grid-cols-2 gap-2">
					<Button variant="default" unifiedSize="lg" disabled={loading} onClick={onDeny}
						>Deny</Button
					>
					<Button
						variant="accent"
						unifiedSize="lg"
						disabled={loading ||
							loadingWorkspaces ||
							accessLoadFailed ||
							(!!toolsetPath && !server) ||
							!grantsWorkspace ||
							(!toolsetPath && unavailable) ||
							(isGateway && !coversAll && served.length === 0) ||
							selectionMissing ||
							scopes.length === 0}
						{loading}
						onClick={onApprove}>Approve</Button
					>
				</div>
			{/if}
		{/if}
	</CenteredModal>
{/if}
