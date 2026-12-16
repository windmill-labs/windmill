<script lang="ts">
	import { Alert, Button } from '$lib/components/common'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import Label from '$lib/components/Label.svelte'
	import Description from '$lib/components/Description.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import { Loader2, Pen, Plus, Trash } from 'lucide-svelte'
	import { AppService, SettingService, WorkspaceService } from '$lib/gen'
	import type { GuestUsage } from '$lib/gen'
	import { enterpriseLicense, userStore } from '$lib/stores'
	import { isCloudHosted } from '$lib/cloud'
	import { canUserBypassRuleKind, protectionRulesState } from '$lib/workspaceProtectionRules.svelte'
	import { useOperatingUser } from '$lib/components/operatingWorkspace.svelte'
	import { instanceUi } from '$lib/instanceUi'
	import {
		appLinkOrigin,
		CUSTOM_PATH_RE,
		CUSTOM_PATH_RULE,
		customPathError,
		customUrlBaseOf,
		secretUrlOf,
		type AppAccessMode
	} from './appAccess'

	interface Props {
		workspace: string
		/** The deployed path, or the path the app will be created at. */
		appPath: string
		rawApp?: boolean
		mode: AppAccessMode
		onModeChange: (mode: AppAccessMode) => void | Promise<void>
		/** The link, the secret URL and embedding, which exist only once the app is deployed. */
		deployed?: boolean
		customPath?: string | undefined
		/** Shows the custom URL. On a deployed app it writes at once; before the first deploy it is
		 *  taken by the create. */
		onCustomPathChange?: (customPath: string | null) => void | Promise<void>
		disabled?: boolean
	}

	let {
		workspace,
		appPath,
		rawApp = false,
		mode,
		onModeChange,
		deployed = false,
		customPath,
		onCustomPathChange,
		disabled = false
	}: Props = $props()

	// The toggle group keeps the option it was clicked to, so a change the server refuses would
	// stay highlighted while `mode` never moved. Remounting it once each change settles makes it
	// show the stored mode either way.
	let toggleKey = $state(0)
	async function selectMode(next: AppAccessMode) {
		try {
			await onModeChange(next)
		} finally {
			toggleKey++
		}
	}

	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)
	let isAdmin = $derived(!!actingUser?.is_admin || !!actingUser?.is_super_admin)

	// Admins always pass the backend check. Everyone else fails closed while the workspace
	// protection rules load, so a toggle the rules will restrict is never briefly enabled.
	let rulesetsLoaded = $derived(protectionRulesState.rulesets !== undefined)
	let canSetAnonymous = $derived(
		isAdmin ||
			(rulesetsLoaded &&
				canUserBypassRuleKind('RestrictAnonymousAppDeployment', $userStore ?? undefined))
	)
	let canSetGuest = $derived(
		isAdmin ||
			(rulesetsLoaded &&
				canUserBypassRuleKind('RestrictGuestAppDeployment', $userStore ?? undefined))
	)

	// The server refuses every deploy that leaves an app public on a free cloud workspace, so an
	// already-public app can only be switched away from it. Read for `workspace`, which a session
	// editor can set to another workspace than the one navigated to.
	let premium = $state<boolean | undefined>(undefined)
	let publicNeedsPlan = $derived(isCloudHosted() && premium === false)

	let guestUsage = $state<GuestUsage | undefined>(undefined)
	// The backend decides; the hostname stands in until it answers, the shared cloud being the
	// only deployment where guests are unavailable.
	let guestsAvailable = $derived(guestUsage?.available ?? !isCloudHosted())

	let globalWorkspacedRoute = $state(false)
	let secretUrl: string | undefined = $state(undefined)

	function load() {
		if (isCloudHosted()) {
			WorkspaceService.getIsPremium({ workspace })
				.then((p) => (premium = p))
				.catch(() => (premium = undefined))
		}
		WorkspaceService.getGuestUsage({ workspace })
			.then((u) => (guestUsage = u))
			.catch(() => (guestUsage = undefined))
		if (onCustomPathChange) {
			SettingService.getGlobal({ key: 'app_workspaced_route' })
				.then((s) => (globalWorkspacedRoute = (s as boolean) ?? false))
				.catch(() => (globalWorkspacedRoute = false))
		}
		if (!deployed) return
		AppService.getPublicSecretOfApp({ workspace, path: appPath })
			.then((s) => (secretUrl = s))
			.catch(() => (secretUrl = undefined))
	}
	load()

	let embedMode = $state(false)
	let linkOrigin = $derived(appLinkOrigin(mode === 'anonymous', $instanceUi))
	let secretUrlHref = $derived(
		secretUrl ? secretUrlOf(workspace, secretUrl, linkOrigin) : undefined
	)
	let appUrl = $derived(
		`${window.location.origin}/${rawApp ? 'apps_raw' : 'apps'}/get/${appPath}?workspace=${workspace}`
	)

	// Custom URL: at most one per app. Adding, editing and removing it each write at once.
	let editingCustomPath = $state(false)
	let customPathInput = $state('')
	let customPathErr: string | undefined = $state(undefined)
	let savingCustomPath = $state(false)
	// Shown to admins on EE; the dialog's own writes disable the controls rather than hide them.
	let mayEditCustomPath = $derived(!!$enterpriseLicense && isAdmin)
	// Checked as the user types; whether the path is free is asked only on save.
	let customPathFormatErr = $derived(
		customPathInput !== '' && !CUSTOM_PATH_RE.test(customPathInput) ? CUSTOM_PATH_RULE : undefined
	)
	// A save's error stays only while the field still holds the value it was raised for.
	let customPathErrFor: string | undefined = $state(undefined)
	let shownCustomPathErr = $derived(
		customPathFormatErr ?? (customPathErrFor === customPathInput ? customPathErr : undefined)
	)
	let canSaveCustomPath = $derived(
		!disabled &&
			!savingCustomPath &&
			customPathInput !== '' &&
			customPathInput !== customPath &&
			!customPathFormatErr
	)
	let customUrlBase = $derived(customUrlBaseOf(workspace, globalWorkspacedRoute, linkOrigin))
	let fullCustomUrl = $derived(customUrlBase + (customPath ?? ''))
	// The guest JWT rides on the custom URL when set, else on the secret URL.
	let guestJwtBase = $derived(customPath ? fullCustomUrl : secretUrlHref)

	function editCustomPath() {
		customPathInput = customPath ?? ''
		customPathErr = undefined
		editingCustomPath = true
	}

	async function saveCustomPath(next: string | null) {
		if (!onCustomPathChange || savingCustomPath) return
		savingCustomPath = true
		customPathErrFor = next ?? customPathInput
		try {
			customPathErr = next === null ? undefined : await customPathError(workspace, next, customPath)
			if (customPathErr) return
			await onCustomPathChange(next)
		} catch (err) {
			customPathErr = `Could not check whether the path is free: ${err}`
		} finally {
			savingCustomPath = false
		}
		// A refused write leaves the deployed path as it was: keep the field open to retry.
		if ((customPath ?? null) === next) editingCustomPath = false
	}

	function toEmbedSnippet(url: string): string {
		return `<iframe src="${url}" title="Windmill app" width="100%" height="600"></iframe>`
	}

	// The URL/Embed toggle only picks the format. Every link on the tab follows it, the JWT ones
	// included: a JWT link also works as a plain redirect target.
	function formatLink(url: string): string {
		return embedMode ? toEmbedSnippet(url) : url
	}
</script>

<div class="flex flex-col gap-4">
	{#if publicNeedsPlan}
		<Alert type="info" title="Public apps require a paid plan" size="xs">
			On Windmill Cloud, publishing or updating an app that anyone can open without signing in
			requires a paid plan.
			{#if mode == 'anonymous'}
				Switch this app to Members to deploy it.
			{/if}
			<a href="/workspace_settings?tab=premium" target="_blank" class="underline"
				>Upgrade this workspace</a
			>
		</Alert>
	{:else if rulesetsLoaded && !canSetAnonymous && mode != 'anonymous'}
		<Alert type="warning" title="Restricted by a workspace protection rule" size="xs">
			Opening this app to anyone with the link is restricted to workspace admins and bypass users by
			a workspace protection rule
		</Alert>
	{/if}
	{#if rulesetsLoaded && !canSetGuest && mode != 'guest' && guestsAvailable}
		<Alert type="warning" title="Restricted by a workspace protection rule" size="xs">
			Opening this app to guests is restricted to workspace admins and bypass users by a workspace
			protection rule
		</Alert>
	{/if}
	<div class="flex flex-col gap-1">
		<div>
			{#key toggleKey}
				<ToggleButtonGroup
					selected={mode}
					{disabled}
					onSelected={(m) => {
						if (m && m !== mode) selectMode(m as AppAccessMode)
					}}
				>
					{#snippet children({ item })}
						<ToggleButton
							label="Members"
							value="publisher"
							tooltip="Workspace members with read access on this app."
							{item}
						/>
						<ToggleButton
							label="Guests"
							value="guest"
							disabled={mode != 'guest' && (!guestsAvailable || !canSetGuest)}
							tooltip={!guestsAvailable
								? 'Not available on Windmill Cloud. Guests require a self-hosted instance or a dedicated Windmill Cloud deployment.'
								: "Anyone your identity provider authenticates who has no Windmill account, plus workspace members. No membership, no seat up to the instance's allowance."}
							{item}
						/>
						<ToggleButton
							label="Public"
							value="anonymous"
							disabled={mode != 'anonymous' && (publicNeedsPlan || !canSetAnonymous)}
							tooltip={publicNeedsPlan
								? 'Requires a paid plan on Windmill Cloud.'
								: 'Anyone with the secret URL. No login.'}
							{item}
						/>
					{/snippet}
				</ToggleButtonGroup>
			{/key}
		</div>
		<div class="text-xs text-secondary">
			{#if mode == 'anonymous'}
				Anyone holding the secret URL can open this app without signing in.
			{:else if mode == 'guest'}
				{#if !guestsAvailable}
					Guests are not available on Windmill Cloud, so this app still admits members only. They
					require a self-hosted instance or a dedicated Windmill Cloud deployment.
				{:else}
					Anyone your identity provider authenticates can open this app without a Windmill account.
					They join no workspace. Members of this workspace can open it too.
					{#if guestUsage}
						{guestUsage.guest_count} of {guestUsage.free_allowance} free guests used across this instance
						in the last {guestUsage.window_days} days; beyond that,
						{guestUsage.metered
							? 'every four guests count as one seat'
							: 'new guests are refused until the count drops'}.
					{/if}
				{/if}
			{:else}
				The people with access to the app, signed in to Windmill.
			{/if}
		</div>
	</div>

	{#if deployed}
		<Label label={mode == 'publisher' ? 'Link' : 'Secret URL'}>
			{#snippet action()}
				{#if mode == 'publisher' || secretUrlHref}
					<Toggle
						size="xs"
						checked={embedMode}
						on:change={(e) => (embedMode = e.detail)}
						options={{ left: 'URL', right: 'Embed' }}
					/>
				{/if}
			{/snippet}
			{#if mode == 'publisher'}
				<ClipboardPanel content={formatLink(appUrl)} size="md" />
				{#if embedMode}
					<div class="text-2xs text-secondary">
						Viewers sign in to Windmill inside the iframe, so the embedding page must share
						Windmill's top-level domain. To skip that login, open it with a JWT from your own
						product.
					</div>
				{/if}
				<!-- The link above only takes a Windmill login. Embedders that sign their own users in
				     append an external JWT to the secret URL instead (`/public/<ws>/<secret>/<jwt>`),
				     which only self-hosted enterprise instances verify, against their own issuer. CE gets
				     the section with an EE notice in place of the snippet; cloud cannot set an issuer. -->
				{#if !isCloudHosted()}
					<CollapseLink text="Open with a JWT from your own product">
						<div class="flex flex-col gap-2">
							{#if !$enterpriseLicense}
								<Description
									link="https://www.windmill.dev/docs/advanced/external_auth_with_jwt"
									class="text-2xs text-hint"
								>
									Opening the app with a JWT your backend signs, without a Windmill login, is an
									Enterprise Edition feature.
								</Description>
							{:else}
								{#if secretUrlHref}
									<ClipboardPanel content={formatLink(`${secretUrlHref}/YOUR_JWT`)} size="md" />
								{:else}
									<Loader2 size={16} class="animate-spin" />
								{/if}
								<Description
									link="https://www.windmill.dev/docs/advanced/external_auth_with_jwt"
									class="text-2xs text-hint"
								>
									Open the app without a Windmill login: replace <code>YOUR_JWT</code> with a JWT
									your backend signs with the instance's external JWT key (<code
										>JWT_EXT_JWKS_URL</code
									>). Its user needs read access to this app.
								</Description>
							{/if}
						</div>
					</CollapseLink>
				{/if}
			{:else if secretUrlHref}
				<ClipboardPanel content={formatLink(secretUrlHref)} size="md" />
				<div class="text-2xs text-secondary">
					{#if embedMode}
						Paste this iframe snippet into another app.
						{#if rawApp}
							To embed it in a cross-origin isolated page, add <code>wm_coep=on</code>
							<Tooltip
								>Sets the cross-origin isolation headers (COEP) on the app, which such a page
								requires of its iframes. The app then only loads cross-origin resources that send
								CORS or a Cross-Origin-Resource-Policy header.</Tooltip
							> to the URL.
						{/if}
						(if requiring login, top-level domain of embedding app must be the same as the one of Windmill)
					{:else}
						An unguessable link. Switch to <b>Embed</b> for an iframe snippet. Only the latest deployed
						version is served.
					{/if}
				</div>
			{:else}
				<Loader2 size={16} class="animate-spin" />
			{/if}
		</Label>
	{:else if mode != 'publisher'}
		<Label label="Secret URL">
			<span class="text-xs text-secondary">
				The first deploy creates an unguessable link to this app. Copy it from Share or Settings
				once the app is deployed.
			</span>
		</Label>
	{/if}

	{#if onCustomPathChange}
		<Label
			label="Custom URL"
			for="customPath"
			eeOnly
			tooltip="Serve the app at a path you pick, on top of its link."
		>
			{#snippet action()}
				{#if !customPath && !editingCustomPath}
					<Button
						variant="default"
						unifiedSize="sm"
						startIcon={{ icon: Plus }}
						disabled={!mayEditCustomPath || disabled}
						onclick={editCustomPath}
					>
						Add custom URL
					</Button>
				{/if}
			{/snippet}
			{#if editingCustomPath}
				<div class="flex flex-row gap-2 items-start">
					<div class="grow min-w-0 flex flex-col gap-1">
						<TextInput
							inputProps={{
								id: 'customPath',
								autocomplete: 'off',
								placeholder: 'invoices',
								onkeydown: (e: KeyboardEvent) => {
									if (e.key === 'Enter' && canSaveCustomPath) saveCustomPath(customPathInput)
								}
							}}
							size="sm"
							bind:value={customPathInput}
							error={shownCustomPathErr}
						/>
						{#if shownCustomPathErr}
							<span class="text-2xs text-red-600 dark:text-red-400">{shownCustomPathErr}</span>
						{:else}
							<span class="text-2xs text-secondary truncate">
								{customUrlBase}{customPathInput || 'invoices'}
							</span>
						{/if}
					</div>
					<Button
						variant="default"
						unifiedSize="sm"
						disabled={!canSaveCustomPath}
						loading={savingCustomPath}
						onclick={() => saveCustomPath(customPathInput)}
					>
						Save
					</Button>
					<Button
						variant="subtle"
						unifiedSize="sm"
						disabled={savingCustomPath}
						onclick={() => (editingCustomPath = false)}
					>
						Cancel
					</Button>
				</div>
			{:else if customPath}
				<div class="flex flex-row gap-1 items-center">
					<div class="grow min-w-0">
						{#if deployed}
							<ClipboardPanel content={formatLink(fullCustomUrl)} size="md" />
						{:else}
							<div class="flex flex-col gap-0.5">
								<span class="text-xs text-primary truncate">{fullCustomUrl}</span>
								<span class="text-2xs text-secondary">Served once the app is deployed.</span>
							</div>
						{/if}
					</div>
					{#if mayEditCustomPath}
						<Button
							variant="subtle"
							unifiedSize="md"
							iconOnly
							startIcon={{ icon: Pen }}
							aria-label="Edit custom URL"
							disabled={disabled || savingCustomPath}
							onclick={editCustomPath}
						/>
						<Button
							variant="subtle"
							destructive
							unifiedSize="md"
							iconOnly
							startIcon={{ icon: Trash }}
							aria-label="Remove custom URL"
							{disabled}
							loading={savingCustomPath}
							onclick={() => saveCustomPath(null)}
						/>
					{/if}
				</div>
			{/if}
			{#if $enterpriseLicense && !isAdmin}
				<span class="text-2xs text-secondary">Only workspace admins can set a custom URL.</span>
			{/if}
		</Label>
	{/if}

	{#if deployed}
		{#if mode == 'guest' && guestJwtBase && guestsAvailable}
			<CollapseLink text="Open with a guest JWT from your own product">
				<div class="flex flex-col gap-2">
					<div class="text-xs text-secondary">
						To open this app for a user your own product already authenticates, mint a short-lived
						JWT in your backend and append it to the app URL as <code>guest.&lt;jwt&gt;</code>. Each
						token is its own seatless guest, confined to this app. Without a JWT, viewers of the
						secret URL above sign in through your identity provider; with one, your backend vouches
						for them and they see no login. Available on every edition, no enterprise license
						needed.
					</div>
					<div class="text-xs text-secondary">
						Windmill verifies the token against the workspace's guest JWT key (Workspace settings →
						Guests): a PEM public key or a JWKS URL{#if !isCloudHosted()}, or the instance's
							configured issuer (<code>JWT_EXT_JWKS_URL</code>) when no workspace key is set{/if}.
						Set the <b>public</b> half there; in your backend, sign each token with the matching
						<b>private</b> key using RS256/384/512, PS256/384/512 or ES256/384 (symmetric HS* is
						refused), carrying <code>email</code>, <code>workspace_id</code> =
						<code>{workspace}</code>,
						<code>app_path</code> = <code>{appPath}</code> and <code>exp</code> (at most 24h ahead).
					</div>
					<ClipboardPanel content={formatLink(`${guestJwtBase}/guest.YOUR_GUEST_JWT`)} size="md" />
					<div class="text-2xs text-secondary">
						Replace <code>YOUR_GUEST_JWT</code> with the token your backend signs per user. Past the
						instance's free guest allowance a new guest email is refused (see the count above); guests
						already seen in the window keep working.
					</div>
				</div>
			</CollapseLink>
		{/if}

		<Description
			link="https://www.windmill.dev/docs/advanced/external_auth_with_jwt#embed-public-apps-using-your-own-authentification"
			class="text-2xs text-hint"
		>
			You can embed this app in your own product, for your own users.
		</Description>
	{/if}
</div>
