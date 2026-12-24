<script lang="ts">
	import { Plus, X } from 'lucide-svelte'
	import CollapseLink from './CollapseLink.svelte'
	import IconedResourceType from './IconedResourceType.svelte'
	import Toggle from './Toggle.svelte'
	import { enterpriseLicense } from '$lib/stores'
	import Button from './common/button/Button.svelte'
	import TextInput from './text_input/TextInput.svelte'
	import Password from './Password.svelte'
	import SettingCard from './instanceSettings/SettingCard.svelte'
	import SlackAppSetup from './common/slack/SlackAppSetup.svelte'
	import {
		SLACK_SOCKET_MODE_LABEL,
		SLACK_SOCKET_MODE_TOOLTIP
	} from './common/slack/slackAppManifest'
	import PkceToggle from './PkceToggle.svelte'
	import { isCloudHosted } from '$lib/cloud'
	import SsoLogoutUrl from './SsoLogoutUrl.svelte'

	interface Props {
		name: string
		value: any
		login?: boolean
		eeOnly?: boolean
	}

	let { name, value = $bindable(), login = true, eeOnly = false }: Props = $props()

	// Socket Mode is on while an app-level token is saved; switching it off drops the token, so
	// the connection closes once the settings are saved.
	let slackSocketModeChoice: boolean | undefined = $state(undefined)
	let slackSocketMode = $derived(slackSocketModeChoice ?? Boolean(value?.['app_token']))
	function setSlackSocketMode(on: boolean) {
		slackSocketModeChoice = on
		if (!on && value) {
			value['app_token'] = undefined
		}
	}

	// Must match the provider names Login.svelte falls back to when display_name is empty.
	const defaultLoginName: Record<string, string> = {
		google: 'Google',
		microsoft: 'Microsoft',
		github: 'GitHub',
		gitlab: 'GitLab'
	}

	// For Microsoft SSO, the tenants live in the login_config URLs (several tenants:
	// `organizations` in the URLs and the list in allowed_tenants). The field keeps what was
	// typed while it still parses to the stored list, so a half-typed list ("a, ") is not
	// rewritten under the cursor. For Teams, we bind directly to value['tenant'].
	let microsoftTenantDraft: string | undefined = $state(undefined)

	const sharedAuthorities = ['common', 'organizations', 'consumers']
	const tenantIdPattern = /^[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/i

	function parseTenants(text: string): string[] {
		return text
			.split(/[\s,]+/)
			.map((t) => t.trim())
			.filter((t) => t !== '')
	}

	function tenantsOf(v: any): string[] {
		const authUrl = v?.['login_config']?.['auth_url']
		if (typeof authUrl != 'string') return []
		const allowed = v['allowed_tenants']
		if (Array.isArray(allowed) && allowed.length > 0) return allowed
		const authority = authUrl.split('/')[3]
		return authority ? [authority] : []
	}

	let microsoftTenant: string = $derived.by(() => {
		const stored = tenantsOf(value)
		return microsoftTenantDraft !== undefined &&
			parseTenants(microsoftTenantDraft).join(',') === stored.join(',')
			? microsoftTenantDraft
			: stored.join(', ')
	})

	function setMicrosoftTenant(text: string) {
		microsoftTenantDraft = text
		if (!value) return
		const tenants = parseTenants(text)
		if (tenants.join(',') === tenantsOf(value).join(',')) return
		const { allowed_tenants: _, login_config: __, ...rest } = value
		if (tenants.length == 0) {
			value = rest
			return
		}
		const authority = tenants.length == 1 ? tenants[0] : 'organizations'
		value = {
			...rest,
			...(tenants.length > 1 ? { allowed_tenants: tenants } : {}),
			login_config: {
				auth_url: `https://login.microsoftonline.com/${authority}/oauth2/v2.0/authorize`,
				token_url: `https://login.microsoftonline.com/${authority}/oauth2/v2.0/token`,
				userinfo_url: `https://graph.microsoft.com/oidc/userinfo`,
				scopes: ['openid', 'profile', 'email']
			}
		}
	}

	let microsoftTenantProblem: string | undefined = $derived.by(() => {
		if (name != 'microsoft') return undefined
		const tenants = parseTenants(microsoftTenant)
		if (tenants.length == 0 || tenants.some((t) => sharedAuthorities.includes(t.toLowerCase()))) {
			return 'Required: Microsoft sign-in is accepted only for the tenants named here. Enter your Directory (tenant) ID.'
		}
		if (tenants.length > 1 && tenants.some((t) => !tenantIdPattern.test(t))) {
			return 'Several tenants are entered as Directory (tenant) IDs, e.g. 00000000-0000-0000-0000-000000000000.'
		}
		return undefined
	})

	let enabled = $derived(value != undefined && !(eeOnly && !$enterpriseLicense))
</script>

<div class="flex flex-col gap-2">
	<!-- svelte-ignore a11y_label_has_associated_control -->
	<label
		class="text-xs flex gap-4 items-center font-semibold text-emphasis {enabled ? 'rounded' : ''}"
		><div class="w-[120px]"><IconedResourceType {name} after={true} /></div>
		<Toggle
			checked={enabled}
			disabled={eeOnly && !$enterpriseLicense}
			on:change={(e) => {
				if (e.detail) {
					if (name === 'ms_teams') {
						value = { id: '', secret: '', tenant: '' }
					} else if (login) {
						value = { id: '', secret: '', pkce: true }
					} else {
						value = { id: '', secret: '' }
					}
				} else {
					value = undefined
				}
			}}
		/>
		{#if eeOnly && !$enterpriseLicense}
			<div class="text-xs"> (EE only) </div>
		{/if}
	</label>
	{#if enabled}
		<SettingCard class="mb-4 flex flex-col gap-6">
			{#if name != 'slack' && name != 'ms_teams'}
				<label class="flex flex-col gap-1">
					<span class="text-emphasis font-semibold text-xs">Display name</span>
					<span class="block text-secondary font-normal text-xs"
						>Shown on the login page as "Continue with &lt;name&gt;". Leave empty to use the
						provider name.</span
					>
					<TextInput
						inputProps={{ type: 'text', placeholder: defaultLoginName[name] ?? name }}
						bind:value={value['display_name']}
					/>
				</label>
			{/if}
			<label class="flex flex-col gap-1">
				<span class="text-emphasis font-semibold text-xs">Client Id</span>
				<TextInput
					inputProps={{ type: 'text', placeholder: 'Client Id' }}
					bind:value={value['id']}
				/>
			</label>
			<label for="{name}_client_secret" class="flex flex-col gap-1">
				<span class="text-emphasis font-semibold text-xs">Client Secret</span>
				<Password
					id="{name}_client_secret"
					placeholder="Client Secret"
					bind:password={value['secret']}
				/>
			</label>
			{#if name == 'slack'}
				<label for="slack_signing_secret" class="flex flex-col gap-1">
					<span class="text-emphasis font-semibold text-xs">Signing Secret</span>
					<Password
						id="slack_signing_secret"
						placeholder="Signing Secret"
						bind:password={value['signing_secret']}
					/>
					<span class="text-2xs text-hint">
						Lets Windmill check that requests come from Slack. Required for AI agents; recommended
						for <code>/windmill</code> commands.
					</span>
				</label>
				{#if !isCloudHosted()}
					<div class="flex flex-col gap-1">
						<Toggle
							bind:checked={() => slackSocketMode, setSlackSocketMode}
							size="xs"
							eeOnly
							disabled={!$enterpriseLicense && !slackSocketMode}
							options={{
								right: SLACK_SOCKET_MODE_LABEL,
								rightTooltip: SLACK_SOCKET_MODE_TOOLTIP
							}}
						/>
						{#if slackSocketMode}
							<label for="slack_app_token" class="flex flex-col gap-1">
								<span class="text-emphasis font-semibold text-xs">App-level token</span>
								<Password
									id="slack_app_token"
									placeholder="xapp-..."
									bind:password={value['app_token']}
								/>
								<span class="text-2xs text-hint">
									Generated under Basic Information in the Slack app's settings, with the
									<code>connections:write</code> scope.
								</span>
							</label>
						{/if}
					</div>
				{/if}
			{/if}
			{#if name == 'microsoft' || name == 'ms_teams'}
				<label class="flex flex-col gap-1">
					<span class="text-emphasis font-semibold text-xs">Tenant Id</span>
					{#if name === 'ms_teams'}
						<TextInput
							inputProps={{ type: 'text', placeholder: 'Tenant Id' }}
							bind:value={value['tenant']}
						/>
					{:else}
						<span class="block text-secondary font-normal text-xs"
							>The Directory (tenant) ID from the app registration's Overview page. To admit several
							tenants, separate their IDs with commas.</span
						>
						<TextInput
							inputProps={{ type: 'text', placeholder: 'Tenant Id' }}
							bind:value={() => microsoftTenant, setMicrosoftTenant}
							error={microsoftTenantProblem}
						/>
						{#if microsoftTenantProblem}
							<span class="text-red-600 dark:text-red-400 text-xs">{microsoftTenantProblem}</span>
						{/if}
					{/if}
				</label>
			{:else if login}
				<label class="flex flex-col gap-1">
					<span class="text-emphasis font-semibold text-xs">Allowed domains</span>
					<div class="flex flex-col gap-1">
						{#each value?.['allowed_domains'] ?? [] as domain, idx}
							<div class="flex gap-2">
								<input
									class="max-w-96 w-full"
									type="text"
									bind:value={value['allowed_domains'][idx]}
									onkeyup={(e) => {
										if (domain == '') {
											value['allowed_domains'] = value['allowed_domains']?.filter(
												(d) => d != domain
											)
										}
									}}
								/>
								<button
									class="text-primary text-xs rounded hover:bg-surface-hover"
									onclick={() => {
										value['allowed_domains'] = value['allowed_domains']?.filter((d) => d != domain)
										if (value['allowed_domains'].length == 0) {
											value['allowed_domains'] = undefined
										}
									}}
								>
									<X size={14} />
								</button>
							</div>
						{/each}
						<div class="flex gap-2">
							<Button
								variant="default"
								unifiedSize="md"
								startIcon={{ icon: Plus }}
								onclick={() => {
									value['allowed_domains'] = [...(value['allowed_domains'] ?? []), 'mydomain.com']
								}}
								>Add domain
							</Button>
						</div>
					</div>
				</label>
			{/if}
			{#if login}
				<PkceToggle bind:pkce={value['pkce']} />
				<SsoLogoutUrl bind:logoutUrl={value['logout_url']} />
			{/if}
			{#if name == 'google'}
				<CollapseLink text="Instructions">
					<div class="text-xs text-primary rounded-md">
						Create a new OAuth 2.0 Client <a
							href="https://console.cloud.google.com/apis/credentials"
							target="_blank">in Google console</a
						>
						and set the redirect URI to <code>BASE_URL/user/login_callback/google</code>
						where BASE_URL is what you configured as core BASE_URL
					</div>
				</CollapseLink>
			{:else if name == 'slack'}
				<CollapseLink text="Set up slack">
					<SlackAppSetup socketMode={slackSocketMode} />
				</CollapseLink>
			{:else if name == 'microsoft'}
				<CollapseLink text="Instructions">
					<div class="text-xs text-primary border rounded-md p-4 space-y-3">
						<div>
							<strong>1. Create App Registration</strong>
							<div class="ml-4 mt-1">
								Create a new OAuth 2.0 Client <a
									href="https://portal.azure.com/#blade/Microsoft_AAD_RegisteredApps/ApplicationsListBlade"
									target="_blank"
									class="inline-flex items-center gap-1 whitespace-nowrap">in Microsoft portal</a
								>:
								<ul class="list-disc ml-4 mt-1 space-y-1">
									<li>Click <strong>"Add"</strong> → <strong>"App Registration"</strong></li>
									<li
										>Select <strong
											>"Accounts in this organizational directory only (Default Directory only -
											Single tenant)"</strong
										></li
									>
									<li
										>To admit several tenants, select <strong
											>"Accounts in any organizational directory (Multitenant)"</strong
										> and enter each tenant's ID in the Tenant Id field</li
									>
								</ul>
							</div>
						</div>

						<div>
							<strong>2. Authentication Configuration</strong>
							<div class="ml-4 mt-1">
								In the <strong>"Authentication"</strong> tab:
								<ul class="list-disc ml-4 mt-1 space-y-1">
									<li>Set the redirect URI to <strong>Web</strong></li>
									<li
										>Add redirect URI: <code class="bg-surface px-1 rounded text-xs"
											>BASE_URL/user/login_callback/microsoft</code
										></li
									>
								</ul>
							</div>
						</div>

						<div>
							<strong>3. Copy Credentials</strong>
							<div class="ml-4 mt-1">
								Copy the following values to Windmill:
								<ul class="list-disc ml-4 mt-1 space-y-1">
									<li>Copy <strong>"Directory (tenant ID)"</strong> to the tenant ID field</li>
									<li>Copy <strong>"Application (client) ID"</strong> to the Client ID field</li>
									<li
										>Create a secret in <strong>"Client credentials"</strong> and copy to Client Secret
										field</li
									>
								</ul>
							</div>
						</div>

						<div>
							<strong>4. API Permissions</strong>
							<div class="ml-4 mt-1">
								Under <strong>"Delegated Permissions"</strong>, include:
								<ul class="list-disc ml-4 mt-1 space-y-1">
									<li>Sign in</li>
									<li>Read user profile</li>
								</ul>
							</div>
						</div>
					</div>
				</CollapseLink>
			{:else if name == 'ms_teams'}
				<CollapseLink text="Instructions">
					<div class="text-xs text-primary rounded-md">
						Follow this guide on <a
							href="https://www.windmill.dev/docs/misc/setup_oauth#microsoft-teams"
							target="_blank">Windmill Docs</a
						>
						to create a new Microsoft Teams App. Then paste Client ID, Tenant ID, and Client Secret here.
						The same app serves the Teams bot (Enterprise Edition) and the Microsoft Teams OAuth resource:
						to connect that resource, also add the redirect URI
						<code>BASE_URL/oauth/callback/ms_teams</code> and the delegated Microsoft Graph permissions
						you need to the app.
					</div>
				</CollapseLink>
			{/if}
		</SettingCard>
	{/if}
</div>
