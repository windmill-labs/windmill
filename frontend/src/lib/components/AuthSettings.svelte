<script lang="ts">
	import { enterpriseLicense } from '$lib/stores'
	import { Alert, Button, Tab, Tabs } from './common'

	import OAuthSetting from '$lib/components/OAuthSetting.svelte'
	import OktaSetting from './OktaSetting.svelte'
	import PkceToggle from './PkceToggle.svelte'
	import SsoLogoutUrl from './SsoLogoutUrl.svelte'
	import Auth0Setting from './Auth0Setting.svelte'
	import KeycloakSetting from './KeycloakSetting.svelte'
	import CustomSso from './CustomSso.svelte'
	import AuthentikSetting from '$lib/components/AuthentikSetting.svelte'
	import AutheliaSetting from '$lib/components/AutheliaSetting.svelte'
	import PocketIdSetting from '$lib/components/PocketIdSetting.svelte'
	import KanidmSetting from '$lib/components/KanidmSetting.svelte'
	import ZitadelSetting from '$lib/components/ZitadelSetting.svelte'
	import NextcloudSetting from '$lib/components/NextcloudSetting.svelte'
	import CustomOauth from './CustomOauth.svelte'
	import Password from './Password.svelte'
	import { capitalize, type Item } from '$lib/utils'
	import ClipboardPanel from './details/ClipboardPanel.svelte'
	import Toggle from './Toggle.svelte'
	import DropdownV2 from './DropdownV2.svelte'
	import { APP_TO_ICON_COMPONENT } from './icons'
	import { Check, ExternalLink, Plus, Circle, X } from 'lucide-svelte'
	import AzureOauthSettings from './AzureOauthSettings.svelte'
	import { tick, untrack } from 'svelte'
	import { SvelteSet } from 'svelte/reactivity'
	import { Popover } from './meltComponents'
	import SettingsPageHeader from './settings/SettingsPageHeader.svelte'
	import oauthConnectRegistry from '$oauth_connect_registry'
	import { hasExplicitUrls, normalizeInstanceInput, templatedConnectConfig } from './oauthRegistry'
	import { OauthService } from '$lib/gen'
	import { resourceTypeDisplayName } from './resourceTypeDisplay'
	import { sendUserToast } from '$lib/toast'

	interface Props {
		// Per-instance OAuth providers (Snowflake, ServiceNow, …): instance name
		// keyed by provider, used to build their per-instance connect_config URLs.
		// Required (and always bound by InstanceSettings) so it is never undefined.
		instanceInputs: Record<string, string>
		oauths?: Record<string, any>
		/** The OAuth settings as last saved, to tell what an unsaved edit changes. */
		savedOauths?: Record<string, any>
		requirePreexistingUserForOauth?: boolean
		baseUrl?: string
		scim?: import('svelte').Snippet
		tab?: 'sso' | 'oauth' | 'scim'
		hideTabs?: boolean
	}

	let {
		instanceInputs = $bindable(),
		oauths = $bindable(),
		savedOauths = {},
		requirePreexistingUserForOauth = $bindable(),
		baseUrl,
		scim,
		tab = $bindable('sso'),
		hideTabs = false
	}: Props = $props()

	// The callback lands on a frontend route, so a base url that is not the origin
	// the admin is browsing is almost always a misconfiguration.
	let browserOrigin = typeof window !== 'undefined' ? window.location.origin : ''
	let baseUrlMismatch = $derived(
		!!baseUrl && !!browserOrigin && baseUrl.replace(/\/$/, '') !== browserOrigin
	)

	$effect(() => {
		if (oauths == undefined) {
			oauths = {}
		}
		if (requirePreexistingUserForOauth == undefined) {
			requirePreexistingUserForOauth = false
		}
	})

	const windmillBuiltinsBase = [
		'azure_oauth',
		'github',
		'gitlab',
		'bitbucket',
		'slack',
		'gsheets',
		'gdrive',
		'gmail',
		'gcal',
		'gforms',
		'gdocs',
		'gchat',
		'gcloud',
		'gworkspace',
		'basecamp',
		'linkedin',
		'quickbooks',
		'visma',
		'sage_intacct',
		'spotify',
		'zoho',
		'xero',
		'apify',
		'docusign',
		'salesforce',
		'outreach',
		'notion',
		'hubspot',
		'asana'
	]
	// Providers whose registry entry (`backend/oauth_connect.json`) carries a
	// `sandbox` URL block. Each one gets a sibling `<name>_sandbox` dropdown
	// entry and is treated as a builtin so we don't render the custom-URL form
	// — the URLs come from the registry sandbox block. Derived at build time
	// from the registry so adding a sandbox to a provider needs no frontend
	// change.
	const windmillBuiltinsWithSandbox = Object.entries(oauthConnectRegistry)
		.filter(([, cfg]) => cfg && typeof cfg === 'object' && 'sandbox' in cfg)
		.map(([name]) => name)
	// Per-instance providers (Snowflake, ServiceNow, …): registry entries that
	// carry a `connect_config_template`. Derived from the registry so adding a
	// new one needs only a JSON entry — they get a builtin tile + the generic
	// instance-name input below, with no frontend change.
	// Every per-instance templated provider gets a settings tile + instance input:
	// authorization-code ones (ServiceNow) provide an `auth_url`, client-credentials-only
	// ones (Coupa) provide only a `token_url`. The admin enters their instance host so
	// the shared credentials point at the right endpoint.
	const connectConfigTemplates: Record<string, any> = Object.fromEntries(
		Object.entries(oauthConnectRegistry)
			.filter(([, cfg]) => cfg && typeof cfg === 'object' && 'connect_config_template' in cfg)
			// ms_teams has the pinned Teams tile instead: its tenant field fills the template.
			.filter(([name]) => name !== 'ms_teams')
			.map(([name, cfg]) => [name, (cfg as any).connect_config_template])
	)
	const windmillBuiltinsTemplated = Object.keys(connectConfigTemplates)
	const windmillBuiltins = [
		...windmillBuiltinsBase,
		...windmillBuiltinsWithSandbox.map((n) => `${n}_sandbox`),
		...windmillBuiltinsTemplated
	]
	// Keys the SSO section renders with its own tile. An SSO entry shares its `oauths` key
	// with the connect list, so one that is not also a connect provider must stay out of
	// that list: shown there it reads as a broken custom provider, and removing it deletes
	// the SSO login.
	const ssoTileKeys = [
		'authelia',
		'authentik',
		'google',
		'microsoft',
		'github',
		'gitlab',
		'jumpcloud',
		'okta',
		'auth0',
		'keycloak',
		'slack',
		'kanidm',
		'zitadel',
		'nextcloud',
		'pocketid'
	]
	const ssoOnlyKeys = ssoTileKeys.filter((k) => !windmillBuiltins.includes(k))
	function hasConnectUrls(entry: any): boolean {
		const c = entry?.connect_config
		return !!(c && (c.auth_url || c.token_url))
	}
	// SSO-only keys that hold a connect client. Sticky until removed with ✕: deciding from
	// the live URL fields would unmount the editor while an admin clears a URL to retype it.
	const connectKeysUnderSso = new SvelteSet<string>()
	$effect(() => {
		for (const k of ssoOnlyKeys) {
			if (hasConnectUrls(oauths?.[k])) untrack(() => connectKeysUnderSso.add(k))
		}
	})

	/** Resolve a `<name>_sandbox` key to its parent registry entry (sandbox
	 * variants inherit the parent's grant_types), matching the connect dialog. */
	function canonicalRegistryKey(name: string): string {
		return name.endsWith('_sandbox') ? name.slice(0, -'_sandbox'.length) : name
	}

	/** The static registry declares client credentials for this provider */
	function registryCcCapable(name: string): boolean {
		return (
			(oauthConnectRegistry as Record<string, any>)[
				canonicalRegistryKey(name)
			]?.grant_types?.includes('client_credentials') ?? false
		)
	}

	/** The static registry supports authorization code for this provider. A
	 * provider with no explicit grant_types defaults to authorization code. */
	function registryAuthCodeCapable(name: string): boolean {
		const reg = (oauthConnectRegistry as Record<string, any>)[canonicalRegistryKey(name)]
		if (!reg) return false
		return reg.grant_types ? reg.grant_types.includes('authorization_code') : true
	}

	/** Built-in provider that only supports client credentials (e.g. Coupa): no
	 * authorization-code flow to choose, so the grant is fixed. */
	function registryCcOnly(name: string): boolean {
		return registryCcCapable(name) && !registryAuthCodeCapable(name)
	}

	function grants(name: string): string[] {
		return oauths?.[name]?.['grant_types'] ?? ['authorization_code']
	}

	function setGrant(name: string, grant: string, on: boolean) {
		if (!oauths?.[name]) return
		oauths[name]['grant_types'] = [
			...grants(name).filter((g) => g !== grant),
			...(on ? [grant] : [])
		]
	}

	/** Client-credentials connections use this entry's id and secret. An entry saved
	 * before `share_client_credentials` existed shares through its grant alone. */
	function sharesCc(name: string, entries = oauths): boolean {
		const entry = entries?.[name]
		return (
			!!entry &&
			(entry['grant_types'] ?? ['authorization_code']).includes('client_credentials') &&
			entry['share_client_credentials'] !== false
		)
	}

	/** A built-in provider offers bring-your-own client credentials from the registry
	 * alone, so its entry carries the grant only to share. A custom provider keeps the
	 * grant when sharing stops: it is what lets users bring their own. */
	function setSharesCc(name: string, on: boolean, custom: boolean) {
		if (!oauths?.[name]) return
		if (on || !custom) setGrant(name, 'client_credentials', on)
		oauths[name]['share_client_credentials'] = on
	}

	/** Custom providers only: users connect with their own client ID and secret. */
	function setServerToServer(name: string, on: boolean) {
		if (!oauths?.[name]) return
		setGrant(name, 'client_credentials', on)
		oauths[name]['share_client_credentials'] = false
	}

	let testingCc: Record<string, boolean> = $state({})

	/** Run the client-credentials exchange with the entry as it stands, saved or not. */
	async function testClientCredentials(name: string) {
		const tmpl = connectConfigTemplates[name]
		const entry = { ...$state.snapshot(oauths?.[name]) }
		const instance = tmpl ? normalizeInstanceInput(tmpl, instanceInputs[name] ?? '') : ''
		if (tmpl && !hasExplicitUrls(tmpl, instance, entry.connect_config)) {
			entry.connect_config = templatedConnectConfig(tmpl, instance)
		}
		testingCc[name] = true
		try {
			sendUserToast(await OauthService.testOauthClientCredentials({ requestBody: { name, entry } }))
		} catch (e) {
			sendUserToast(e?.body ?? e?.message ?? String(e), true)
		} finally {
			testingCc[name] = false
		}
	}

	let showCustomOAuthForm = $state(false)
	let customOAuthName = $state('')
	let customNameInput = $state<HTMLInputElement>()
	let dropdownOpen = $state(false)

	let ssoPopoverOpen = $state(false)
	let ssoClientName = $state('')
	let ssoNameInput = $state<HTMLInputElement>()

	function createOAuthClient(name: string) {
		if (oauths && name) {
			// Create a new object to ensure the new item is added at the end
			const newOauths = { ...oauths }
			newOauths[name] = {
				id: '',
				secret: '',
				// A built-in client-credentials-only entry exists only to offer one-click connections.
				...(registryCcOnly(name)
					? { grant_types: ['client_credentials'], share_client_credentials: true }
					: { grant_types: ['authorization_code'] })
			}
			oauths = newOauths
			dropdownOpen = false
		}
	}

	function handleCustomOAuthClient() {
		showCustomOAuthForm = true
		customOAuthName = ''
		dropdownOpen = false
		// Focus the input on next tick
		tick().then(() => {
			customNameInput?.focus()
		})
	}

	function submitCustomOAuthClient() {
		const trimmedName = customOAuthName.trim()
		if (ssoOnlyKeys.includes(trimmedName)) {
			sendUserToast(
				`"${trimmedName}" is reserved for the ${trimmedName} SSO login, pick another name`,
				true
			)
			return
		}
		if (trimmedName) {
			createOAuthClient(trimmedName)
			showCustomOAuthForm = false
			customOAuthName = ''
		}
	}

	function cancelCustomOAuthForm() {
		showCustomOAuthForm = false
		customOAuthName = ''
	}

	function handleCustomOAuthKeydown(event: KeyboardEvent) {
		if (event.key === 'Enter') {
			event.preventDefault()
			submitCustomOAuthClient()
		} else if (event.key === 'Escape') {
			event.preventDefault()
			cancelCustomOAuthForm()
		}
	}

	function handleSsoPopoverOpen() {
		ssoPopoverOpen = true
		ssoClientName = ''
		// Focus the input on next tick
		tick().then(() => {
			ssoNameInput?.focus()
		})
	}

	function submitSsoClient() {
		const trimmedName = ssoClientName.trim()
		if (trimmedName && oauths) {
			// Create a new object to ensure the new item is added at the end
			const newOauths = { ...oauths }
			newOauths[trimmedName] = { id: '', secret: '', pkce: true, login_config: {} }
			oauths = newOauths
			ssoPopoverOpen = false
			ssoClientName = ''
		}
	}

	function cancelSsoPopover() {
		ssoPopoverOpen = false
		ssoClientName = ''
	}

	function handleSsoKeydown(event: KeyboardEvent) {
		if (event.key === 'Enter') {
			event.preventDefault()
			submitSsoClient()
		} else if (event.key === 'Escape') {
			event.preventDefault()
			cancelSsoPopover()
		}
	}

	function getOAuthProviderIcon(name: string) {
		// Sandbox variants share the parent provider's icon.
		const lookup = name.endsWith('_sandbox') ? name.slice(0, -'_sandbox'.length) : name

		// Handle special cases
		if (lookup === 'teams') {
			return APP_TO_ICON_COMPONENT.ms_teams_webhook
		}
		if (lookup === 'snowflake_oauth') {
			return APP_TO_ICON_COMPONENT.snowflake
		}
		if (lookup === 'azure_oauth') {
			return APP_TO_ICON_COMPONENT.azure
		}

		// Try direct mapping, fallback to Circle icon if not found
		return APP_TO_ICON_COMPONENT[lookup as keyof typeof APP_TO_ICON_COMPONENT] || Circle
	}

	function generateOAuthDropdownItems(): Item[] {
		const items: Item[] = []

		// Add built-in providers that are not already configured
		windmillBuiltinsBase.forEach((name) => {
			// Only show providers that are not already in the oauths object
			if (!oauths || !oauths[name]) {
				const icon = getOAuthProviderIcon(name)
				items.push({
					displayName: capitalize(name),
					action: () => createOAuthClient(name),
					icon: icon
				})
			}
		})

		// Add sandbox variants for providers that have sandbox URLs in the registry
		windmillBuiltinsWithSandbox.forEach((name) => {
			const sandboxKey = `${name}_sandbox`
			if (!oauths || !oauths[sandboxKey]) {
				const icon = getOAuthProviderIcon(name)
				items.push({
					displayName: `${capitalize(name)} (sandbox)`,
					action: () => createOAuthClient(sandboxKey),
					icon: icon
				})
			}
		})

		// Add per-instance providers (registry entries with a connect_config_template)
		windmillBuiltinsTemplated.forEach((name) => {
			if (!oauths || !oauths[name]) {
				const icon = getOAuthProviderIcon(name)
				items.push({
					// Prefer the template's display_name (properly cased, e.g. "ServiceNow")
					// over capitalize(name) which yields "Servicenow"/"Snowflake_oauth".
					displayName: connectConfigTemplates[name]?.display_name ?? capitalize(name),
					action: () => createOAuthClient(name),
					icon: icon
				})
			}
		})

		// Add custom option
		items.push({
			displayName: `Custom OAuth client ${!$enterpriseLicense ? '(requires ee)' : ''}`,
			action: handleCustomOAuthClient,
			disabled: !$enterpriseLicense
		})

		return items
	}
</script>

<!-- A way the entry cannot go without: shown as set rather than as a switch. -->
{#snippet fixedWay(label: string, description: string)}
	<div class="flex flex-col gap-1">
		<div class="flex items-center gap-2 text-xs text-primary">
			<Check size={14} class="text-green-500 shrink-0" />{label}
		</div>
		<span class="text-2xs text-secondary">{description}</span>
	</div>
{/snippet}

{#if !hideTabs}
	<div>
		<Tabs bind:selected={tab} class="mb-4">
			<Tab value="sso" label="SSO" />
			<Tab value="oauth" label="OAuth" />
			<Tab value="scim" label="SCIM/SAML" />
		</Tabs>
	</div>
{/if}

<div class="mb-6">
	{#if oauths}
		{#if tab === 'sso'}
			<SettingsPageHeader
				title="Single Sign-On"
				description="Configure SSO providers to let users authenticate using their existing identity provider credentials. To test SSO, save the settings and try logging in from an incognito window."
				link="https://www.windmill.dev/docs/misc/setup_oauth#sso"
			/>
			{#if !$enterpriseLicense || $enterpriseLicense.endsWith('_pro')}
				<Alert type="info" title="Limited to 10 SSO users">
					Without EE, the number of SSO users is limited to 10. SCIM/SAML is available on EE
				</Alert>
				<div class="mb-2"></div>
			{/if}
			<div class="flex gap-2 py-4">
				<Toggle
					options={{
						right: 'Require users to have been added manually to Windmill to sign in through SSO'
					}}
					bind:checked={requirePreexistingUserForOauth}
				/>
			</div>
			<div class="flex flex-col gap-4 py-4">
				<OAuthSetting name="google" bind:value={oauths['google']} />
				<OAuthSetting name="microsoft" bind:value={oauths['microsoft']} />
				<OktaSetting bind:value={oauths['okta']} />
				<Auth0Setting bind:value={oauths['auth0']} />
				<OAuthSetting name="github" bind:value={oauths['github']} />
				<OAuthSetting name="gitlab" bind:value={oauths['gitlab']} />
				<OAuthSetting name="jumpcloud" bind:value={oauths['jumpcloud']} />
				<KeycloakSetting bind:value={oauths['keycloak']} />
				<AuthentikSetting bind:value={oauths['authentik']} />
				<AutheliaSetting bind:value={oauths['authelia']} />
				<PocketIdSetting bind:value={oauths['pocketid']} />
				<KanidmSetting bind:value={oauths['kanidm']} />
				<ZitadelSetting bind:value={oauths['zitadel']} />
				<NextcloudSetting bind:value={oauths['nextcloud']} {baseUrl} />
				{#each Object.keys(oauths) as k}
					{#if !ssoTileKeys.includes(k) && oauths[k] && 'login_config' in oauths[k]}
						{#if oauths[k]}
							<div class="flex flex-col gap-2 pb-4">
								<div class="flex flex-row items-center gap-2">
									<!-- svelte-ignore a11y_label_has_associated_control -->
									<label class="text-xs font-semibold text-emphasis">{k}</label>
									<Button
										variant="subtle"
										destructive
										iconOnly
										unifiedSize="sm"
										startIcon={{ icon: X }}
										onclick={() => {
											if (oauths) {
												delete oauths[k]
												oauths = { ...oauths }
											}
										}}
									/>
								</div>
								<div class="p-4 rounded bg-surface-tertiary shadow-sm">
									<label class="block pb-6">
										<span class="text-primary font-semibold text-xs">Login button name</span>
										<span class="block text-secondary font-normal text-xs"
											>Shown on the login page as "Continue with &lt;name&gt;". Leave empty to use the provider name.</span
										>
										<input
											type="text"
											placeholder="Company SSO"
											bind:value={oauths[k]['display_name']}
										/>
									</label>
									<label class="block pb-6">
										<span class="text-primary font-semibold text-xs">Client Id</span>
										<input type="text" placeholder="Client Id" bind:value={oauths[k]['id']} />
									</label>
									<label for="{k}_client_secret_sso" class="block pb-6">
										<span class="text-primary font-semibold text-xs">Client Secret</span>
										<Password
											id="{k}_client_secret_sso"
											placeholder="Client Secret"
											bind:password={oauths[k]['secret']}
										/>
									</label>
									{#if !windmillBuiltins.includes(k) && k != 'slack'}
										<CustomSso bind:login_config={oauths[k]['login_config']} />
										<PkceToggle bind:pkce={oauths[k]['pkce']} />
										<SsoLogoutUrl bind:logoutUrl={oauths[k]['logout_url']} />
									{/if}
								</div>
							</div>
						{/if}
					{/if}
				{/each}
			</div>
			<div class="flex justify-start py-4">
				<Popover placement="bottom-start" bind:isOpen={ssoPopoverOpen} onClose={cancelSsoPopover}>
					{#snippet trigger()}
						<Button
							variant="default"
							hover="yo"
							size="sm"
							endIcon={{ icon: Plus }}
							disabled={!$enterpriseLicense}
							onclick={handleSsoPopoverOpen}
						>
							Add custom SSO client {!$enterpriseLicense ? '(requires ee)' : ''}
						</Button>
					{/snippet}
					{#snippet content()}
						<div class="flex flex-col gap-2 p-4 min-w-64">
							<div class="flex gap-2">
								<input
									type="text"
									placeholder="Custom SSO client name"
									bind:value={ssoClientName}
									onkeydown={handleSsoKeydown}
									class="flex-1 px-3 py-2 text-sm border rounded"
									bind:this={ssoNameInput}
								/>
								<Button
									size="sm"
									variant="accent"
									disabled={!ssoClientName.trim()}
									onclick={submitSsoClient}
								>
									Add
								</Button>
								<Button size="sm" variant="subtle" onclick={cancelSsoPopover}>Cancel</Button>
							</div>
						</div>
					{/snippet}
				</Popover>
			</div>
		{:else if tab === 'oauth'}
			<SettingsPageHeader
				title="OAuth"
				description="Connect third-party services like Slack, Teams or Google to let users authenticate directly from Windmill and automatically obtain access tokens."
				link="https://www.windmill.dev/docs/misc/setup_oauth#oauth"
			/>
			<div class="h-1"></div>
			<OAuthSetting login={false} name="slack" bind:value={oauths['slack']} />
			<div class="h-6"></div>
			<OAuthSetting login={false} name="ms_teams" bind:value={oauths['ms_teams']} />
			<div class="h-6"></div>

			{#each Object.keys(oauths) as k}
				{#if oauths[k] && !('login_config' in oauths[k]) && (!ssoOnlyKeys.includes(k) || connectKeysUnderSso.has(k))}
					<!-- 'teams' is the pre-rename key of ms_teams, kept for rolling upgrades -->
					{#if !['slack', 'ms_teams', 'teams'].includes(k) && oauths[k]}
						{@const IconComponent = getOAuthProviderIcon(k) as any}
						{@const headerLabel = k.endsWith('_sandbox')
							? `${k.slice(0, -'_sandbox'.length)} (sandbox)`
							: k}
						{@const custom = !windmillBuiltins.includes(k)}
						{@const providerName = resourceTypeDisplayName(k)}
						{@const authCode = grants(k).includes('authorization_code')}
						{@const shared = sharesCc(k)}
						{@const ownCc = custom && grants(k).includes('client_credentials')}
						{@const single = !custom && (!registryCcCapable(k) || registryCcOnly(k))}
						{@const credsSet = !!(oauths[k]['id'] && oauths[k]['secret'])}
						{@const ccDesc = custom
							? 'Users connect as this app without entering anything or seeing its secret.'
							: 'Users connect as this app without entering anything or seeing its secret. Users can still connect with their own client credentials.'}
						<div class="flex flex-col gap-2 pb-6">
							<div class="flex flex-row items-center gap-2">
								<IconComponent size={24} width="24" height="24" class="shrink-0" />
								<!-- svelte-ignore a11y_label_has_associated_control -->
								<label class="text-xs font-semibold text-emphasis">{headerLabel}</label>
								<Button
									variant="subtle"
									destructive
									onclick={() => {
										if (oauths) {
											if (ssoOnlyKeys.includes(k)) {
												// The same key is also the SSO login: drop only the connect part.
												const { connect_config, grant_types, share_client_credentials, ...rest } =
													oauths[k]
												oauths[k] = rest
												connectKeysUnderSso.delete(k)
											} else {
												delete oauths[k]
											}
											oauths = { ...oauths }
										}
									}}
									iconOnly
									unifiedSize="sm"
									startIcon={{ icon: X }}
									wrapperClasses="h-fit w-fit"
								/>
							</div>
							<div class="p-4 border rounded-md flex flex-col gap-6">
								{#if k === 'azure_oauth' || custom || connectConfigTemplates[k]}
									<div class="flex flex-col gap-3">
										<span class="text-xs font-semibold text-emphasis">Provider</span>
										{#if k === 'azure_oauth'}
											<AzureOauthSettings bind:connect_config={oauths[k]['connect_config']} />
										{:else if custom}
											<CustomOauth
												bind:connect_config={oauths[k]['connect_config']}
												requireAuthUrl={authCode}
												requireTokenUrl={grants(k).length > 0}
											/>
										{/if}
										{#if connectConfigTemplates[k]}
											{@const tmpl = connectConfigTemplates[k]}
											<label class="block">
												<span class="text-primary font-semibold text-xs flex gap-2 items-center">
													{#if tmpl.help_url}
														<a href={tmpl.help_url} target="_blank">{tmpl.label}</a><ExternalLink
															size={12}
														/>
													{:else}
														{tmpl.label}
													{/if}
												</span>
												<input
													type="text"
													placeholder={tmpl.placeholder}
													required={true}
													bind:value={instanceInputs[k]}
												/>
											</label>
										{/if}
									</div>
								{/if}
								{#if custom}
									{@const supportsDesc =
										'The provider accepts the client credentials grant. Users can connect with their own client ID and secret.'}
									<!-- Sharing needs the client credentials grant, so it is fixed while sharing is on. -->
									{#if shared}
										{@render fixedWay('Supports client credentials', supportsDesc)}
									{:else}
										<div class="flex flex-col gap-1">
											<Toggle
												size="xs"
												options={{ right: 'Supports client credentials' }}
												checked={ownCc}
												on:change={(e) => setServerToServer(k, e.detail)}
											/>
											<span class="text-2xs text-secondary">{supportsDesc}</span>
										</div>
									{/if}
								{/if}
								<div class="flex flex-col gap-3">
									<span class="text-xs font-semibold text-emphasis">OAuth app</span>
									<label>
										<span class="text-primary font-semibold text-xs">Client Id</span>
										<input type="text" placeholder="Client Id" bind:value={oauths[k]['id']} />
									</label>
									<div class="flex flex-col gap-1">
										<label for="{k}_client_secret_oauth">
											<span class="text-primary font-semibold text-xs">Client Secret</span>
											<Password
												id="{k}_client_secret_oauth"
												placeholder="Client Secret"
												bind:password={oauths[k]['secret']}
											/>
										</label>
										{#if (authCode || shared) && !credsSet}
											<span class="text-2xs text-red-500"
												>Add the client ID and secret to use this provider.</span
											>
										{/if}
									</div>
									{#if !registryCcOnly(k)}
										<div class="flex flex-col gap-1">
											<span class="text-primary font-semibold text-xs">Redirect URL</span>
											{#if !single}
												<span class="text-2xs text-secondary">Only used by authorization code.</span
												>
											{/if}
											{#if !baseUrl}
												<Alert type="warning" title="No instance base url configured" size="xs">
													Set it in Core settings. The redirect url is built from it, and {k} needs the
													exact value.
												</Alert>
											{:else}
												<ClipboardPanel content="{baseUrl}/oauth/callback/{k}" size="sm" />
											{/if}
											{#if baseUrlMismatch}
												<Alert
													type="warning"
													title="Does not match the url you are on ({browserOrigin})"
													size="xs"
												>
													This is built from the instance base url. Update it in Core settings if it
													is wrong, or {k} will reject the callback.
												</Alert>
											{/if}
										</div>
									{/if}
									<div class="flex flex-col gap-3 mt-2">
										{#if single}
											{#if registryCcOnly(k)}
												{@render fixedWay('Shared client credentials', ccDesc)}
											{:else}
												{@render fixedWay(
													'Authorization code',
													`Users log in with their own ${providerName} account. Each connection acts as the user who logged in.`
												)}
											{/if}
										{:else}
											<div class="flex flex-col gap-1">
												<Toggle
													size="xs"
													options={{ right: 'Authorization code' }}
													checked={authCode}
													on:change={(e) => setGrant(k, 'authorization_code', e.detail)}
												/>
												<span class="text-2xs text-secondary"
													>Users log in with their own {providerName} account. Each connection acts as
													the user who logged in.</span
												>
											</div>
											<div class="flex flex-col gap-1">
												<Toggle
													size="xs"
													options={{ right: 'Shared client credentials' }}
													checked={shared}
													on:change={(e) => setSharesCc(k, e.detail, custom)}
												/>
												<span class="text-2xs text-secondary">{ccDesc}</span>
											</div>
											{#if !shared && sharesCc(k, savedOauths) && savedOauths[k]?.id && savedOauths[k]?.secret}
												<!-- Shared resources fetch the instance's credentials at each refresh. -->
												<Alert
													type="warning"
													title="Existing shared connections will stop working"
													size="xs"
												>
													Resources connected with these shared credentials fail at their next token
													refresh. Users have to connect them again with their own client ID and
													secret.
												</Alert>
											{/if}
										{/if}
										{#if shared && credsSet}
											<Alert type="warning" title="Anyone can act as this app" size="xs">
												Any user with write access in any workspace can create a resource that acts
												as this app's client ID, without seeing its secret.
											</Alert>
											{#if $enterpriseLicense}
												<Button
													variant="default"
													unifiedSize="sm"
													loading={testingCc[k]}
													onclick={() => testClientCredentials(k)}
													wrapperClasses="w-fit"
												>
													Test client credentials
												</Button>
											{/if}
										{/if}
										{#if !single && grants(k).length === 0}
											<span class="text-2xs text-red-500"
												>Turn on at least one option to save this provider.</span
											>
										{/if}
									</div>
								</div>
							</div>
						</div>
					{/if}
				{/if}
			{/each}

			{#if showCustomOAuthForm}
				<div class="flex flex-col gap-2 p-4 border rounded-lg bg-surface">
					<div class="flex gap-2">
						<input
							type="text"
							placeholder="Custom OAuth client name"
							bind:value={customOAuthName}
							onkeydown={handleCustomOAuthKeydown}
							class="flex-1 px-3 py-2 text-sm border rounded"
							bind:this={customNameInput}
						/>
						<Button
							size="sm"
							variant="accent"
							disabled={!customOAuthName.trim()}
							onclick={submitCustomOAuthClient}
						>
							Add
						</Button>
						<Button size="sm" variant="subtle" onclick={cancelCustomOAuthForm}>Cancel</Button>
					</div>
				</div>
			{:else}
				<div class="flex justify-start">
					<DropdownV2
						placement="bottom-start"
						items={generateOAuthDropdownItems}
						btnText="Add OAuth client"
						maxHeight="25vh"
						customMenu={true}
						bind:open={dropdownOpen}
					>
						{#snippet buttonReplacement()}
							<Button variant="default" hover="yo" size="sm" endIcon={{ icon: Plus }}>
								Add OAuth client
							</Button>
						{/snippet}
						{#snippet menu()}
							<div
								class="bg-surface-tertiary dark:border w-56 origin-top-right rounded-lg shadow-lg focus:outline-none overflow-y-auto py-1"
								style="max-height: 25vh;"
							>
								{#each generateOAuthDropdownItems() as item}
									{@const IconComponent = item.icon}
									<button
										class="w-full px-4 py-2 text-left hover:bg-surface-hover transition-colors flex items-center gap-2"
										class:opacity-50={item.disabled}
										disabled={item.disabled}
										onclick={item.action}
									>
										<IconComponent
											size={14}
											width="14"
											height="14"
											class="shrink-0 w-[14px] h-[14px]"
										/>
										<span class="text-xs font-normal text-primary truncate grow min-w-0">
											{item.displayName}
										</span>
									</button>
								{/each}
							</div>
						{/snippet}
					</DropdownV2>
				</div>
			{/if}
		{:else if tab == 'scim'}
			<SettingsPageHeader
				title="SCIM/SAML"
				description="Set up SAML and SCIM to authenticate users using your identity provider."
				link="https://www.windmill.dev/docs/misc/saml_and_scim"
			/>
			{@render scim?.()}
		{/if}
	{/if}
</div>
