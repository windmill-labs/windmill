<script lang="ts">
	import { goto } from '$lib/navigation'
	import { defaultAppRoute } from '$lib/defaultAppRoute'
	import { isWorkspaceId } from '$lib/utils/workspaceId'
	import { page } from '$app/state'

	import { UserService, WorkspaceService } from '$lib/gen'
	import {
		usersWorkspaceStore,
		workspaceStore,
		userStore,
		enterpriseLicense,
		whitelabelNameStore,
		roleCapabilities
	} from '$lib/stores'
	import { parseQueryParams } from '$lib/utils'
	import { getUserExt } from '$lib/user'
	import LoginPageHeader from '$lib/components/LoginPageHeader.svelte'
	import WindmillIcon from '$lib/components/icons/WindmillIcon.svelte'
	import { clearStores } from '$lib/storeUtils'
	import { setLicense } from '$lib/enterpriseUtils'
	import Login from '$lib/components/Login.svelte'
	import LoginHeading from '$lib/components/LoginHeading.svelte'
	import { onMount } from 'svelte'
	import { refreshSuperadmin } from '$lib/refreshUser'
	import { isValidLogoutRedirect, toRedirectTarget } from '$lib/logoutRedirect'
	import { confirmPendingLoginMethod } from '$lib/lastLoginMethod'
	import { usePreloadHome } from '$lib/preloadHome'
	import { parseAccountSettingsHash } from '$lib/components/sidebar/settings'
	import { signupsDisabledReason } from '$lib/workspaceCreation'
	import { Alert } from '$lib/components/common'

	const email = page.url.searchParams.get('email') ?? ''
	const password = page.url.searchParams.get('password') ?? ''
	const error = page.url.searchParams.get('error') ?? undefined
	const offerTotpSetup = page.url.searchParams.get('setup_2fa') === '1'
	const rdFromStorage = localStorage.getItem('rd') || undefined
	if (rdFromStorage) {
		localStorage.removeItem('rd')
	}
	const rawRd = page.url.searchParams.get('rd') ?? rdFromStorage
	// Reduces same-origin full URLs (e.g. the page URL persisted from
	// PublicApp.svelte's /a/[...path]) to relative paths so the post-login
	// redirect can honor them, and drops anything that is not a valid target:
	// a signed-in visitor is redirected without seeing the form.
	const rd = toRedirectTarget(rawRd) ?? undefined

	usePreloadHome()

	let firstTime = $state(false)
	// A third-party login creates the account on first use, so the page only offers sign-up
	// once the instance has one configured. undefined until the card reports what it loaded.
	let hasThirdParty = $state<boolean | undefined>(undefined)

	// null while sign-ups are open, undefined until known.
	let signupsDisabled = $state<string | null | undefined>(undefined)
	void signupsDisabledReason().then((reason) => (signupsDisabled = reason ?? null))

	function clearWindmillCloudCookies() {
		const domain = window.location.hostname
		// Check if the domain ends with ".windmill.dev" but is NOT "app.windmill.dev"
		if (
			domain.endsWith('.windmill.dev') &&
			domain !== 'app.windmill.dev' &&
			domain !== 'internal.windmill.dev'
		) {
			// Remove the "token" cookie for the current domain and its parent domain
			document.cookie = `token=; domain=.windmill.dev; path=/; expires=Thu, 01 Jan 1970 00:00:00 UTC; Secure; SameSite=None`
			document.cookie = `token=; path=/; expires=Thu, 01 Jan 1970 00:00:00 UTC; Secure; SameSite=None`

			console.log('Token cookie removed for windmill cloud instance.')
		}
	}

	onMount(() => {
		clearWindmillCloudCookies()
	})

	async function redirectUser() {
		if (rd?.startsWith('http')) {
			if (isValidLogoutRedirect(rd)) {
				window.location.href = rd
				return
			}
			goto('/')
			return
		}

		try {
			if (!$usersWorkspaceStore) {
				usersWorkspaceStore.set(await WorkspaceService.listUserWorkspaces())
			}
			await refreshSuperadmin()
		} catch {}

		if ($workspaceStore) {
			goto(rd ?? '/')
		} else {
			let workspaceTarget = parseQueryParams(rd ?? undefined)['workspace']
			if (rd && isWorkspaceId(workspaceTarget)) {
				$workspaceStore = workspaceTarget
				goto(rd)
				return
			}

			const allWorkspaces = $usersWorkspaceStore?.workspaces.filter((x) => x.id != 'admins')

			if (allWorkspaces?.length == 1) {
				workspaceStore.set(allWorkspaces[0].id)
				$userStore = await getUserExt($workspaceStore!)

				if (!$roleCapabilities.code) {
					let defaultApp = await WorkspaceService.getWorkspaceDefaultApp({
						workspace: $workspaceStore!
					})
					const defaultAppPage = defaultAppRoute(defaultApp)
					if (defaultAppPage) {
						goto(defaultAppPage)
					} else {
						goto(rd ?? '/')
					}
				} else {
					goto(rd ?? '/')
				}
				// See (root)/+layout.svelte for why /projects/import skips the picker.
			} else if (rd?.startsWith('/user/workspaces') || rd?.startsWith('/projects/import')) {
				goto(rd)
			} else if (rd && rd.startsWith('/#') && parseAccountSettingsHash(rd.slice(1))) {
				goto(`/user/workspaces${rd.slice(1)}`)
			} else {
				goto(`/user/workspaces${rd ? `?rd=${encodeURIComponent(rd)}` : ''}`)
			}
		}
	}

	async function redirectIfNecessary() {
		await UserService.getCurrentEmail()
		// Reached only with a session: an SSO round trip that landed back here worked.
		confirmPendingLoginMethod()
		redirectUser()
	}

	async function checkFirstTimeSetup() {
		firstTime = await (await fetch('/api/auth/is_first_time_setup')).json()
	}

	try {
		setLicense()
		redirectIfNecessary()
		checkFirstTimeSetup()
	} catch {
		clearStores()
	}
</script>

<svelte:head>
	<!-- Linked with a different `rd` from every page, so a crawler meets many URLs
	     for this one form. Nothing about a login page belongs in an index. -->
	<meta name="robots" content="noindex, nofollow" />
</svelte:head>

<!-- Anchored to the top, not centered: the card grows when the password form opens or an
	error appears, and centering would slide the mark and the fields under the pointer. -->
<div class="flex flex-col pt-24 pb-12 sm:px-6 lg:px-8 relative bg-surface-secondary min-h-screen">
	<!-- The one page that keeps the mark in the middle: it names the instance you are logging
		into, so the header's corner lockup would just say it twice. -->
	<LoginPageHeader showBrand={false} />
	<div class="sm:mx-auto sm:w-full sm:max-w-sm">
		<div class="mx-auto flex justify-center">
			{#if !$enterpriseLicense || !$whitelabelNameStore}
				<WindmillIcon height="48px" width="48px" spin="slow" />
			{/if}
		</div>
		<div class="mt-6">
			<LoginHeading
				hasThirdParty={signupsDisabled === undefined ? undefined : hasThirdParty}
				signupsDisabled={!!signupsDisabled}
			/>
		</div>
		{#if signupsDisabled}
			<Alert type="info" title="New sign-ups are disabled" class="mt-6">
				<span class="whitespace-pre-line">{signupsDisabled}</span>
			</Alert>
		{/if}
	</div>

	<div class="mt-6 sm:mx-auto sm:w-full sm:max-w-sm">
		<Login
			{firstTime}
			{rd}
			{error}
			{password}
			{email}
			{offerTotpSetup}
			autoRedirect={false}
			onOptionsLoaded={(options) => (hasThirdParty = options.hasThirdParty)}
		/>
	</div>
</div>
