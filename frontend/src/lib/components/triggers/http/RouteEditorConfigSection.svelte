<script lang="ts">
	import { Alert, Url } from '$lib/components/common'
	import Required from '$lib/components/Required.svelte'
	import Section from '$lib/components/Section.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import { HttpTriggerService, SettingService, type AuthenticationMethod } from '$lib/gen'
	import { instanceUi } from '$lib/instanceUi'
	// import { page } from '$app/state'
	import { getHttpRoute, httpRouteOrigin, isOpenRoute } from './utils'
	import { isCloudHosted } from '$lib/cloud'
	import Toggle from '$lib/components/Toggle.svelte'
	import TestingBadge from '../testingBadge.svelte'
	import { untrack } from 'svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import { useTriggerLock } from '$lib/operatorWriteRights'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'
	const triggerLock = useTriggerLock()

	interface Props {
		initialTriggerPath?: string | undefined
		dirtyRoutePath?: boolean
		route_path: string | undefined
		http_method: 'get' | 'post' | 'put' | 'patch' | 'delete' | undefined
		can_write?: boolean
		static_asset_config?: { s3: string; storage?: string; filename?: string } | undefined
		headless?: boolean
		workspaced_route?: boolean
		isValid?: boolean
		isDraftOnly?: boolean
		showTestingBadge?: boolean
		authentication_method?: AuthenticationMethod
		/** The deployed route's method, undefined for a route not deployed yet. */
		deployedAuthenticationMethod?: AuthenticationMethod
		openOnMainHost?: boolean
	}

	let {
		initialTriggerPath = undefined,
		dirtyRoutePath = $bindable(false),
		route_path = $bindable(),
		http_method = $bindable(),
		can_write = false,
		static_asset_config = $bindable(undefined),
		headless = false,
		workspaced_route = $bindable(false),
		isValid = $bindable(false),
		isDraftOnly = true,
		showTestingBadge = false,
		authentication_method = undefined,
		deployedAuthenticationMethod = undefined,
		openOnMainHost = false
	}: Props = $props()
	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)
	const wsId = $derived($operatingWorkspace)

	let validateTimeout: number | undefined = undefined

	let routeError: string = $state('')
	async function validateRoute(
		routePath: string | undefined,
		method: typeof http_method,
		workspaced_route: boolean
	): Promise<void> {
		if (validateTimeout) {
			clearTimeout(validateTimeout)
		}
		// A read the server only serves over POST, so the write gate refuses it — and this runs on
		// open, including the read-only editor a withdrawn operator is meant to open. Skipping it
		// loses only a warning about a save they cannot perform.
		validateTimeout = setTimeout(async () => {
			if (
				!routePath ||
				!method ||
				!/^(\*[-\w]+$|:?[-\w]+)(\/(\*[-\w]+$|:?[-\w]+))*$/.test(routePath)
			) {
				routeError = 'Endpoint not valid'
			} else if (!$triggerLock && (await routeExists(routePath, method, workspaced_route))) {
				routeError = 'Endpoint already taken'
			} else {
				routeError = ''
			}
			validateTimeout = undefined
		}, 500)
	}
	async function routeExists(
		route_path: string,
		method: Exclude<typeof http_method, undefined>,
		workspaced_route: boolean
	) {
		return await HttpTriggerService.existsRoute({
			workspace: wsId!,
			requestBody: {
				route_path,
				http_method: method,
				trigger_path: initialTriggerPath,
				workspaced_route: workspaced_route
			}
		})
	}

	$effect.pre(() => {
		;[route_path, http_method, workspaced_route]
		untrack(() => {
			validateRoute(route_path, http_method, workspaced_route)
		})
	})

	$effect.pre(() => {
		isValid = routeError === ''
	})

	let fullRoute = $derived(
		getHttpRoute(
			'r',
			route_path,
			workspaced_route,
			wsId ?? '',
			httpRouteOrigin(authentication_method, $instanceUi)
		)
	)
	let publicDomain = $derived($instanceUi?.public_app_domain)
	let open = $derived(isOpenRoute(authentication_method))
	let changesHost = $derived(
		!!deployedAuthenticationMethod && isOpenRoute(deployedAuthenticationMethod) !== open
	)

	$effect.pre(() => {
		!http_method && (http_method = 'post')
	})
	$effect.pre(() => {
		route_path === undefined && (route_path = '')
	})

	// Unknown until the acting user resolves: forcing the prefix on an admin meanwhile would
	// silently save a workspace-prefixed route they never chose.
	let userIsAdmin = $derived(
		operatingUser.resolved(wsId) ? actingUser?.is_admin || actingUser?.is_super_admin : undefined
	)

	let globalHttpWorkspacedRoute = $state(false)

	let effectiveWorkspaced = $derived(workspaced_route || globalHttpWorkspacedRoute)
	let userCanEditConfig = $derived(userIsAdmin || isDraftOnly || effectiveWorkspaced)

	async function loadGlobalHttpWorkspacedRouteSetting() {
		try {
			const setting = await SettingService.getGlobal({ key: 'http_route_workspaced_route' })
			globalHttpWorkspacedRoute = (setting as boolean) ?? false
		} catch (error) {
			globalHttpWorkspacedRoute = false
		}
	}

	loadGlobalHttpWorkspacedRouteSetting()

	$effect.pre(() => {
		// Force workspaced route for non-admins on new triggers only.
		// Existing non-workspaced triggers created by admins can still be edited by non-admins
		// (with restricted fields), so we don't override their workspaced_route value.
		const isNewTrigger = !initialTriggerPath
		if (
			(globalHttpWorkspacedRoute || (userIsAdmin === false && isNewTrigger)) &&
			!workspaced_route
		) {
			workspaced_route = true
			dirtyRoutePath = true
		}
	})
</script>

<div>
	<Section label="HTTP" {headless}>
		{#snippet header()}
			{#if showTestingBadge}
				<TestingBadge />
			{/if}
		{/snippet}
		{#if !userCanEditConfig}
			<Alert type="info" title="Route config restricted" collapsible size="xs">
				Route path, HTTP method, and workspace prefix can only be changed by workspace admins on
				non-workspaced routes
			</Alert>
			<div class="my-2"></div>
		{/if}
		<div class="flex flex-col w-full gap-6">
			<label class="block grow w-full">
				<div class="flex flex-col gap-1">
					<div
						class="text-emphasis text-xs font-semibold flex items-center gap-1 w-full justify-between"
					>
						<div>
							Path
							<Required required={true} />
						</div>
					</div>
					<!-- svelte-ignore a11y_autofocus -->
					<TextInput
						inputProps={{
							autocomplete: 'off',
							disabled: !userCanEditConfig || !can_write,
							oninput: () => {
								dirtyRoutePath = true
							}
						}}
						bind:value={route_path}
						error={routeError !== ''}
					/>
					<div class="text-2xs text-secondary">
						Use ':myparam' for path params and '*mywildcard' for wildcards
					</div>
				</div>
			</label>

			<ToggleButtonGroup
				class="w-auto"
				bind:selected={http_method}
				disabled={!userCanEditConfig || !can_write || !!static_asset_config}
			>
				{#snippet children({ item, disabled })}
					<ToggleButton label="GET" value="get" {item} {disabled} />
					<ToggleButton label="POST" value="post" {item} {disabled} />
					<ToggleButton label="PUT" value="put" {item} {disabled} />
					<ToggleButton label="PATCH" value="patch" {item} {disabled} />
					<ToggleButton label="DELETE" value="delete" {item} {disabled} />
				{/snippet}
			</ToggleButtonGroup>
			<div class="flex flex-col w-full gap-1">
				<Url url={fullRoute} label="Production URL" />
				{#if publicDomain && changesHost}
					<Alert type="warning" size="xs" title="Deploying this changes the route's URL">
						{open
							? `Anyone can call a route without authentication or with a custom script, so it is served from ${publicDomain}.`
							: `A route with authentication is served from ${window.location.host}.`}
						Update whatever calls this route to use the URL above.
					</Alert>
				{:else if publicDomain && open && openOnMainHost}
					<Alert type="warning" size="xs" title="This route has a new URL">
						Anyone can call this route, so it is now served from {publicDomain}. Its old URL on
						{window.location.host} still works, but will stop serving web pages, redirects and downloads.
						Use the URL above instead.
					</Alert>
				{:else if publicDomain && open}
					<div class="text-2xs text-secondary">
						Anyone can call this route, so it is served from {publicDomain}. A route with
						authentication is served from {window.location.host}.
					</div>
				{/if}

				<div class="text-red-600 dark:text-red-400 text-2xs">{dirtyRoutePath ? routeError : ''}</div
				>
				{#if !isCloudHosted()}
					<Toggle
						size="sm"
						checked={workspaced_route}
						disabled={!can_write || !userIsAdmin || globalHttpWorkspacedRoute}
						on:change={() => {
							workspaced_route = !workspaced_route
							dirtyRoutePath = true
						}}
						options={{
							right: globalHttpWorkspacedRoute
								? 'Prefix with workspace (enforced by instance setting)'
								: !userIsAdmin
									? 'Prefix with workspace (required for non-admin users)'
									: 'Prefix with workspace',
							rightTooltip:
								'Prefixes the route with the workspace ID (e.g., {base_url}/api/r/{workspace_id}/{route}). Note: deploying the HTTP trigger to another workspace updates the route workspace prefix accordingly.',
							rightDocumentationLink:
								'https://www.windmill.dev/docs/core_concepts/http_routing#workspace-prefix'
						}}
					/>
				{/if}
			</div>
		</div>
	</Section>
</div>
