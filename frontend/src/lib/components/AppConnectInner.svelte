<script lang="ts">
	import { run } from 'svelte/legacy'

	import { userStore } from '$lib/stores'
	import LabelsInput from './LabelsInput.svelte'
	import IconedResourceType from './IconedResourceType.svelte'
	import {
		addResourceTypeDisplayName,
		isCustomResourceTypeName,
		resourceTypeDisplayName,
		resourceTypeSearchText,
		setResourceTypeDisplayNames,
		sortResourceTypesByMatch
	} from './resourceTypeDisplay'
	import {
		OauthService,
		ResourceService,
		WorkspaceService,
		VariableService,
		WorkspaceIntegrationService,
		type TokenResponse,
		type ResourceType
	} from '$lib/gen'
	import { emptyString, truncateRev, urlize } from '$lib/utils'
	import { registryEntryFor, registryCcCapableFor, stripSandboxSuffix } from './oauthRegistry'
	import { createEventDispatcher, onDestroy, tick } from 'svelte'
	import Path from './Path.svelte'
	import { Badge, ListRow, RadioCard, Skeleton } from './common'
	import Stepper from './common/stepper/Stepper.svelte'
	import { useListHighlight } from './common/listRow/listHighlight.svelte'
	import ApiConnectForm from './ApiConnectForm.svelte'
	import SearchItems from './SearchItems.svelte'
	import WhitelistIp from './WhitelistIp.svelte'
	import { sendUserToast } from '$lib/toast'
	import OauthScopes from './OauthScopes.svelte'
	import autosize from '$lib/autosize'
	import Required from './Required.svelte'
	import Toggle from './Toggle.svelte'
	import { Pen, Search } from 'lucide-svelte'
	import GfmMarkdown from './GfmMarkdown.svelte'
	import { apiTokenApps, forceSecretValue, linkedSecretValue } from './app_connect'
	import type { SchemaProperty } from '$lib/common'
	import TextInput from './text_input/TextInput.svelte'
	import { connectResultOrigin } from '$lib/cookies'
	import {
		clearStoredOAuthResults,
		listenOAuthChannel,
		NATIVE_OAUTH_CHANNEL,
		newOAuthChannel
	} from '$lib/oauthChannel'
	import SyncResourceTypes from './SyncResourceTypes.svelte'
	import {
		alphabetical,
		byPopularity,
		hubResourceTypePicks,
		localResourceTypeCounts,
		recordHubResourceTypePick,
		type PopularityCounts
	} from './pickerPopularity'
	import Label from './Label.svelte'
	import ResourcePathHint from './ResourcePathHint.svelte'
	import SchemaForm from './SchemaForm.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { NATIVE_TRIGGER_SERVICES, serviceForResourceType } from './triggers/native/utils'
	import { aiResourceTypeAlternative } from './copilot/aiResourceProvider'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		step?: number
		resourceType?: string
		isGoogleSignin?: boolean
		disabled?: boolean
		manual?: boolean
		express?: boolean
		workspace?: string
		/**
		 * Fill an existing resource instead of creating one. The path is fixed to it and the
		 * "already exists" guard becomes an update, so a caller holding a resource that is
		 * already there — the import wizard's empty stubs — can connect into it rather than
		 * making the user delete it first and retype the path.
		 *
		 * Opt-in: without it this flow still refuses to write over anything.
		 */
		fillPath?: string
		/** Scopes the caller needs, requested instead of the provider's defaults. */
		requiredScopes?: string[]
		/** Connect through the workspace's OAuth app when it has one: a trigger's connection, or a
		 * reconnect of one made through it. Other connections use the instance's clients. */
		viaWorkspaceApp?: boolean
		/** What the caller's primary button does on the current step. */
		actionLabel?: string
		/** Whether the caller should offer Back on the current step. */
		canGoBack?: boolean
	}

	let {
		step = $bindable(1),
		resourceType = $bindable(''),
		isGoogleSignin = $bindable(false),
		disabled = $bindable(false),
		manual = $bindable(true),
		express = false,
		workspace = undefined,
		fillPath = undefined,
		requiredScopes = [],
		viaWorkspaceApp = false,
		actionLabel = $bindable(),
		canGoBack = $bindable()
	}: Props = $props()

	/**
	 * Steps: 1 resource type, 2 authentication method (skipped when only one is offered),
	 * 3 the method's inputs (a manual resource is saved here), 4 waiting on the OAuth
	 * exchange, 5 path and save of an OAuth resource.
	 */
	type ConnectMethod = 'auth_code' | 'auth_code_user' | 'cc_shared' | 'cc_byo' | 'manual'
	let method: ConnectMethod | undefined = $state(undefined)
	/** Opened on one resource type: the type list was never shown, so there is no going back to it. */
	let openedOnType = $state(false)

	let effectiveWorkspace = $derived(workspace ?? $operatingWorkspace!)

	let isValid = $state(true)

	const nativeLanguagesCategory = [
		'postgresql',
		'mysql',
		'bigquery',
		'snowflake',
		'mssql',
		'graphql',
		'oracledb'
	]

	const SEARCH_INPUT_ID = 'search-resource-type'
	let searchInput: { focus: () => void } | undefined = $state(undefined)

	let filter = $state('')
	let value: string = $state('')
	let valueToken: TokenResponse | undefined = undefined
	let instanceConnects: string[] | undefined = $state(undefined)
	/** Resource types with a workspace OAuth app, which only trigger connections go through. */
	let workspaceApps: string[] = $state([])
	let connects = $derived(
		instanceConnects && viaWorkspaceApp
			? [...new Set([...instanceConnects, ...workspaceApps])]
			: instanceConnects
	)
	/** Per-provider instance-entry metadata, keyed by provider name. */
	let connectsInfo: Record<
		string,
		{
			supports_client_credentials: boolean
			supports_authorization_code: boolean
			has_shared_credentials: boolean
			shares_client_credentials: boolean
		}
	> = $state({})

	/** An instance entry with shared credentials (instance id+secret), which the browser
	 * sign-in needs. Bring-your-own-only entries (no shared creds) are not one. */
	function isSharedConnect(key: string): boolean {
		return connectsInfo[key]?.has_shared_credentials ?? false
	}

	// `resourceType` is always the canonical type (e.g. `docusign`) so resource
	// rows are uniform. `connectClient` carries the suffixed OAuth client name
	// (e.g. `docusign_sandbox`) used to look up credentials/URLs at runtime
	// and stored on `account.client` so token refresh hits the right endpoint.
	let connectClient: string = $state('')
	/** The workspace app's service when the current connection goes through it. */
	let workspaceAppService = $derived(
		viaWorkspaceApp && workspaceApps.includes(connectClient)
			? serviceForResourceType(connectClient)
			: undefined
	)
	let connectsManual: { key: string; img?: string; instructions: string[] }[] | undefined =
		$state(undefined)
	let resourceTypeDescriptions: Record<string, string> = $state({})
	// Types made in this workspace, by the `c_` prefix the resources page adds or by the
	// workspace they live in — the hub sync writes its own into `admins`, which every
	// workspace reads from. `created_by` looks like the same signal but isn't: seeded hub
	// types carry a username too.
	let customResourceTypes: Set<string> = $state(new Set())
	let deprecatedResourceTypes: Set<string> = $state(new Set())

	// Hub descriptions are markdown; a row shows one line of it, where fenced blocks and
	// backticks read as noise.
	const plainDescription = (d: string) =>
		d
			.replace(/```[\s\S]*?```/g, '')
			.replace(/`/g, '')
			.replace(/\s+/g, ' ')
			.trim()
	let args: any = $state({})
	let renderDescription = $state(true)

	function computeCandidates(resourceType: string, argsKeys: string[], passwords: string[]) {
		return apiTokenApps[resourceType]?.linkedSecret
			? ([apiTokenApps[resourceType]?.linkedSecret] as string[])
			: argsKeys.filter(
					(x) =>
						passwords.includes(x) ||
						['token', 'secret', 'key', 'pass', 'private'].some((y) => x.toLowerCase().includes(y))
				)
	}

	let linkedSecrets: string[] = $state([])
	let linkedSecretCandidates: string[] | undefined = $state(undefined)
	function computeDefaultLinkedSecrets(
		resourceType: string,
		argsKeys: string[],
		passwords: string[]
	): string[] {
		linkedSecretCandidates = computeCandidates(resourceType, argsKeys, passwords)
		const forced = forceSecretValue(resourceType)
		if (forced) {
			return [forced]
		}
		const best = linkedSecretCandidates?.sort(
			(ua, ub) => linkedSecretValue(ub) - linkedSecretValue(ua)
		)?.[0]
		return best ? [best] : []
	}

	let scopes: string[] = $state([])
	/** The authorization-code default scopes (instance entry / registry), kept so
	 * toggling back from client-credentials can restore them. */
	let instanceScopes: string[] = $state([])
	let extra_params: [string, string][] = []
	let path: string = $state('')
	let description = $state('')
	let labels: string[] | undefined = $state(undefined)
	let wsSpecific = $state(false)
	let deployTo: string | undefined = $state(undefined)

	/**
	 * Client credentials OAuth flow support
	 * @description Determines if the selected OAuth provider supports client_credentials grant type
	 * alongside the traditional authorization_code flow
	 */
	let supportsClientCredentials = $state(false)

	/**
	 * OAuth flow selection
	 * @description Controls which OAuth flow to use:
	 * - false: authorization_code flow (interactive, requires user consent)
	 * - true: client_credentials flow (server-to-server, no user interaction)
	 */
	let useClientCredentials = $state(false)

	/** Slack v2 grants a user token for `user_scope` and a bot token for `scope`,
	 * from the same app: the registry's `user_scopes` offers the choice. */
	let useUserToken = $state(false)
	/** Both kinds share one resource type, so the default path and description tell them apart. */
	let tokenKind = $derived(
		registryEntry()?.user_scopes && !useClientCredentials
			? useUserToken
				? 'user'
				: 'bot'
			: undefined
	)
	let defaultName = $derived(tokenKind ? `${resourceType}_${tokenKind}` : resourceType)
	let providerName = $derived(resourceTypeDisplayName(resourceType))
	/** Last description filled in from `tokenKind`, replaced on reconnect unless the user edited it. */
	let generatedDescription = ''

	function fillGeneratedDescription() {
		if (description === generatedDescription) {
			description = ''
		}
		generatedDescription = tokenKind ? `${resourceType} ${tokenKind} token` : ''
		if (emptyString(description)) {
			description = generatedDescription
		}
	}

	/**
	 * Client credentials for resource-level OAuth
	 */
	let clientId = $state('')
	let clientSecret = $state('')
	let ccInstance = $state('')
	/** Bring-your-own resource-level token endpoint override (optional). Only sent
	 * for non-instance-templated providers, where it isn't host-pinned. */
	let tokenUrl = $state('')

	let resourceTypeInfo: ResourceType | undefined = $state(undefined)
	let resourceTypeNotFound = $state(false)

	// Both resolve `_sandbox` clients to their parent entry (e.g. salesforce_sandbox ->
	// salesforce) so sandbox connections see the same metadata. Shared with callers that
	// decide whether to open this dialog at all, so the two cannot disagree.
	function registryEntry(): any {
		return registryEntryFor(connectClient, resourceType)
	}

	let resourceTypeAlternative = $derived(aiResourceTypeAlternative(resourceType, args))

	async function switchToResourceType(rt: string, carry: string[] = []) {
		const carried = Object.fromEntries(
			carry.filter((key) => args?.[key] !== undefined).map((key) => [key, args[key]])
		)
		connectClient = rt
		resourceType = rt
		linkedSecrets = []
		args = {}
		await getResourceTypeInfo()
		// The form remounts on the new type's schema and starts from empty arguments, so the
		// fields worth keeping go in after it has.
		await tick()
		args = { ...args, ...carried }
	}

	/** The static registry declares this provider supports client credentials */
	function registryCcCapable(): boolean {
		return registryCcCapableFor(connectClient, resourceType)
	}

	/** Instance-name metadata for providers whose token URL is instance-templated
	 * (carried in `connect_config_template`): the user enters an instance name
	 * instead of a full token URL, and the backend substitutes it into the
	 * fixed-host template so the exchange host stays pinned. */
	let ccInstanceMeta = $derived(
		registryEntry()?.connect_config_template as
			| { label: string; placeholder: string; help_url?: string }
			| undefined
	)

	/** Fields of the resource type the provider's registry entry asks for once the token is
	 * in (`resource_fields`): what no token response carries, like Snowflake's database. A
	 * list rather than "every other field" because most OAuth types also hold the fields of
	 * another way in: ServiceNow's basic-auth password, Bitbucket's app password. */
	let resourceFields = $derived((registryEntry()?.resource_fields as string[] | undefined) ?? [])
	/** The grant's defaults are offered as checkboxes too, so unticking one drops it.
	 * `scope_options` lists authorization-code scopes, invalid in a 2-legged request. */
	let scopeOptions = $derived(
		useClientCredentials
			? defaultCcScopes()
			: useUserToken
				? [...(registryEntry()?.user_scope_options ?? []), ...(registryEntry()?.user_scopes ?? [])]
				: [...(registryEntry()?.scope_options ?? []), ...instanceScopes, ...requiredScopes]
	)

	/** Their slice of the resource type's schema, so they render with the type's own
	 * descriptions; plain text inputs while the type is not synced from the hub. */
	let resourceFieldsSchema = $derived.by(() => {
		const props: Record<string, SchemaProperty> =
			(resourceTypeInfo?.schema as any)?.properties ?? {}
		return {
			$schema: 'https://json-schema.org/draft/2020-12/schema',
			type: 'object',
			order: resourceFields,
			properties: Object.fromEntries(
				resourceFields.map((f) => [f, props[f] ?? { type: 'string', description: '' }])
			),
			required: []
		}
	})

	/** Instance entry declares client credentials but not authorization_code
	 * (custom provider configured with only a token URL) */
	let authCodeUnavailable = $state(false)

	/** Instance entry carries shared client-credentials (id + secret); the user
	 * doesn't enter their own — the exchange runs server-side with those creds */
	let ccInstanceConfigured = $state(false)

	/** Connect with the shared instance credentials (no form) rather than the
	 * bring-your-own form */
	let useSharedInstanceCreds = $derived(method === 'cc_shared')

	/** The ways in this provider offers, read once `getScopesAndParams` has run. A browser
	 * sign-in the registry declares but the instance holds no client for is listed disabled,
	 * so the user learns it exists and who can turn it on. */
	let methodOptions = $derived.by(() => {
		if (workspaceAppService) return [{ method: 'auth_code' as ConnectMethod, disabled: false }]
		const signIn = isSharedConnect(connectClient) && !authCodeUnavailable
		const opts: { method: ConnectMethod; disabled: boolean }[] = []
		if (signIn || (registryEntry()?.grant_types?.includes('authorization_code') ?? false)) {
			opts.push({ method: 'auth_code', disabled: !signIn })
			if (registryEntry()?.user_scopes) {
				opts.push({ method: 'auth_code_user', disabled: !signIn })
			}
		}
		if (ccInstanceConfigured) opts.push({ method: 'cc_shared', disabled: false })
		if (supportsClientCredentials) opts.push({ method: 'cc_byo', disabled: false })
		opts.push({ method: 'manual', disabled: false })
		return opts
	})
	let enabledMethods = $derived(methodOptions.filter((o) => !o.disabled).map((o) => o.method))
	let methodStepShown = $derived(enabledMethods.length > 1)

	function methodCopy(
		m: ConnectMethod,
		disabled: boolean
	): { label: string; description: string; grant: string } {
		const browser = disabled
			? `Needs an OAuth client for ${providerName} in the instance settings.`
			: 'Opens a browser window to authorize.'
		switch (m) {
			case 'auth_code':
				return registryEntry()?.user_scopes
					? {
							label: 'Install the app (bot token)',
							description: `${browser} Acts as the app's bot user, in the channels it is added to.`,
							grant: 'Authorization code'
						}
					: {
							label: `Log in with your ${providerName} account`,
							description: `${browser} The connection acts as you.`,
							grant: 'Authorization code'
						}
			case 'auth_code_user':
				return {
					label: `Log in with your ${providerName} account (user token)`,
					description: `${browser} Acts as you, with access to what you can see: history, DMs and search.`,
					grant: 'Authorization code'
				}
			case 'cc_shared':
				return {
					label: "Connect as this instance's app",
					description:
						'Uses the app configured in the instance settings. No input needed. The connection acts as that app, not as you.',
					grant: 'Client credentials'
				}
			case 'cc_byo':
				return {
					label: 'Connect as your own app',
					description: `Enter the client ID and secret of an app registered in ${providerName}. The connection acts as that app, not as you.`,
					grant: 'Client credentials'
				}
			case 'manual':
				return {
					label: 'Enter credentials manually',
					description: "Fill in the resource's fields yourself, such as an API key or a token.",
					grant: ''
				}
		}
	}

	function selectMethod(m: ConnectMethod) {
		// Re-picking the current method after Back keeps the scopes the user edited.
		if (m === method) return
		method = m
		manual = m === 'manual'
		useClientCredentials = m === 'cc_shared' || m === 'cc_byo'
		useUserToken = m === 'auth_code_user'
		// Each grant starts from its own defaults: most providers reject authorization-code
		// scopes in a 2-legged request, and Slack's user token takes `user_scope`.
		scopes = useClientCredentials
			? defaultCcScopes()
			: useUserToken
				? (registryEntry()?.user_scopes ?? [])
				: // A trigger's connection, or a reconnect, asks for what its caller needs rather
					// than the provider's defaults, meant for scripts (Google's are admin directory ones).
					requiredScopes.length > 0
					? [...new Set(requiredScopes)]
					: instanceScopes
	}

	function backTarget(s: number): number {
		return s >= 4 ? 3 : s == 3 ? (methodStepShown ? 2 : 1) : s == 2 ? 1 : 0
	}
	function canBackFrom(s: number): boolean {
		const t = backTarget(s)
		return !express && t > 0 && (t > 1 || !openedOnType)
	}

	/** Clear CC inputs and scopes so a previous selection never leaks into a new one */
	function resetClientCredentialsState() {
		method = undefined
		supportsClientCredentials = false
		useClientCredentials = false
		useUserToken = false
		authCodeUnavailable = false
		ccInstanceConfigured = false
		clientId = ''
		clientSecret = ''
		ccInstance = ''
		tokenUrl = ''
		scopes = []
		if (description === generatedDescription) {
			description = ''
		}
		generatedDescription = ''
	}

	/** Default scopes for the client-credentials grant. Registry providers use
	 * their `cc_scopes` (auth-code scopes are invalid in a 2-legged request);
	 * custom (non-registry) providers configured at the instance level have no
	 * registry entry, so they keep their admin-configured scopes (`instanceScopes`)
	 * instead of being zeroed. */
	function defaultCcScopes(): string[] {
		const entry = registryEntry()
		return entry ? (entry.cc_scopes ?? []) : instanceScopes
	}

	/** Only an instance OAuth client is a `_sandbox` alias of its parent type; a resource
	 * type's own name may end in `_sandbox` too. */
	function typeOfKey(key: string): string {
		return connects?.includes(key) ? stripSandboxSuffix(key) : key
	}

	function selectType(key: string) {
		connectClient = key
		resourceType = typeOfKey(key)
		// The path form names it after the type, so one generated for another type must go.
		path = ''
		resetClientCredentialsState()
		next()
	}

	let pathError = $state('')

	export async function open(rt?: string) {
		openedOnType = !!rt
		if (!rt) {
			loadResourceTypes()
			loadPopularity()
		}
		step = 1 //express && !manual ? 3 : 1
		// The list is keyboard-driven from the search field, so it takes focus on open.
		tick().then(() => searchInput?.focus())
		value = ''
		description = ''
		labels = undefined
		wsSpecific = false
		const rawRt = rt ?? ''
		connectClient = rawRt
		valueToken = undefined

		resetClientCredentialsState()

		await loadConnects()
		resourceType = typeOfKey(rawRt)
		if (express) {
			// Express drives the browser sign-in with no input, so it needs the instance's client.
			if (!(connects?.includes(connectClient) ?? false)) {
				dispatch(
					'error',
					registryCcCapable()
						? 'Express OAuth setup is not available for client credentials providers'
						: 'Express OAuth setup is not available for non OAuth resource types'
				)
				return
			}
			await getScopesAndParams()
			if (authCodeUnavailable) {
				dispatch('error', 'Express OAuth setup is not available for client credentials providers')
				return
			}
			selectMethod('auth_code')
			step = 3
			next()
		} else if (rt) {
			next()
		}
	}

	/**
	 * Orders the browse list: the types this workspace already has resources of lead, ranked
	 * among themselves by the hub's pick counts, then everything else on the same counts.
	 * `byPopularity` carries the full rule. The list waits on it, so it renders once and in
	 * order rather than re-sorting under the pointer; the hub is the slow signal, so it gets
	 * `HUB_PICKS_WAIT_MS` and is left out past that, never holding the list.
	 */
	let popularity: (a: string, b: string) => number = $state(alphabetical)
	let popularityReady = $state(false)
	const HUB_PICKS_WAIT_MS = 1500

	async function loadPopularity() {
		if (effectiveWorkspace) {
			const none: PopularityCounts = {}
			const [hub, local] = await Promise.all([
				Promise.race([
					hubResourceTypePicks(effectiveWorkspace).catch(() => none),
					new Promise<PopularityCounts>((r) => setTimeout(() => r(none), HUB_PICKS_WAIT_MS))
				]),
				localResourceTypeCounts(effectiveWorkspace).catch(() => none)
			])
			popularity = byPopularity(hub, local)
		}
		popularityReady = true
	}

	async function loadConnects() {
		if (!instanceConnects) {
			const apps = WorkspaceIntegrationService.listNativeTriggerWorkspaceApps({
				workspace: effectiveWorkspace
			})
				.then((services) => services.map((s) => NATIVE_TRIGGER_SERVICES[s].resourceType))
				// Absent from builds without integration triggers.
				.catch(() => [] as string[])
			try {
				const list = (await OauthService.listOauthConnects()).filter(
					(x) => x.name != 'supabase_wizard'
				)
				connectsInfo = Object.fromEntries(list.map((x) => [x.name, x]))
				workspaceApps = await apps
				instanceConnects = list.map((x) => x.name)
			} catch (e) {
				connectsInfo = {}
				workspaceApps = await apps
				instanceConnects = []
				console.error('Error loading OAuth connects', e)
			}
		}
	}

	// Google's terms require its own button on the control that starts the sign-in, which is
	// the step-3 Connect of a browser sign-in: the earlier steps only pick, and a manual or
	// client-credentials step 3 never reaches Google's sign-in. Every registry provider that
	// signs in through Google's authorize endpoint counts; `google` itself is a login
	// provider, not a registry entry.
	run(() => {
		isGoogleSignin =
			step == 3 &&
			!manual &&
			!useClientCredentials &&
			(resourceType == 'google' ||
				(registryEntryFor(resourceType)?.auth_url?.startsWith('https://accounts.google.com/') ??
					false))
	})

	run(() => {
		disabled =
			(step == 1 && resourceType == '') ||
			(step == 2 && !method) ||
			(step == 3 &&
				(manual
					? value == '' &&
						args &&
						args['token'] == '' &&
						args['password'] == '' &&
						args['api_key'] == '' &&
						args['key'] == '' &&
						linkedSecrets.length > 0
					: useClientCredentials &&
						!useSharedInstanceCreds &&
						(clientId.trim() == '' ||
							clientSecret.trim() == '' ||
							(!!ccInstanceMeta && ccInstance.trim() == '')))) ||
			step == 4 ||
			(step == 5 && pathError != '') ||
			// The manual form's own validity: it must not hold Next once the form is left.
			(step == 3 && manual && !isValid)
	})

	run(() => {
		canGoBack = canBackFrom(step)
		actionLabel = step == 3 && !manual ? 'Connect' : step <= 2 ? 'Next' : 'Save'
	})

	export async function loadResourceTypes() {
		if (connectsManual) {
			return
		}
		const availableRts = await ResourceService.listResourceTypeNames({
			workspace: effectiveWorkspace
		})
		// The prefix alone identifies a workspace-made type, and it rides on the names call the
		// list already needs — so the custom section survives the full list below 403ing.
		customResourceTypes = new Set(availableRts.filter(isCustomResourceTypeName))

		// Descriptions only feed search, so they are fetched off the critical path and
		// allowed to fail: `resources/type/list` is not on the public app domain's route
		// allow-list (`listnames` is), and it carries every type's full schema. Awaiting it
		// would hold the list behind a request nothing on screen needs -- in a published
		// app, behind one that is guaranteed to 403. resourceTypeDescriptions feeds a
		// $derived, so search re-ranks when they land.
		ResourceService.listResourceType({ workspace: effectiveWorkspace })
			.then((types) => {
				setResourceTypeDisplayNames(types)
				resourceTypeDescriptions = Object.fromEntries(
					types.filter((t) => t.description).map((t) => [t.name, t.description!])
				)
				deprecatedResourceTypes = new Set(types.filter((t) => t.deprecated).map((t) => t.name))
				// A type sitting in this workspace was made here too, but only the full list carries
				// `workspace_id`. Inside `admins` the two are indistinguishable — every type lives
				// there — so the prefix is all there is to go on.
				customResourceTypes = new Set([
					...customResourceTypes,
					...types.filter((t) => t.workspace_id && t.workspace_id !== 'admins').map((t) => t.name)
				])
			})
			.catch(() => {})

		connectsManual = availableRts.map(
			(x) =>
				({
					key: x,
					...(apiTokenApps[x] ?? {
						instructions: '',
						img: undefined,
						linkedSecret: undefined
					})
				}) as { key: string; img?: string; instructions: string[] }
		)
		const filteredNativeLanguages = filteredConnectsManual?.filter(
			(o) => nativeLanguagesCategory?.includes(o[0]) ?? false
		)

		try {
			filteredConnectsManual = [
				...(filteredNativeLanguages ?? []),
				...(filteredConnectsManual ?? []).filter(
					({ key }) => !nativeLanguagesCategory.includes(key)
				)
			]
		} catch (e) {}
	}

	// The window the connect was opened in: only its callback page may complete it.
	let connectPopup: Window | null = null

	function popupListener(event: MessageEvent) {
		let data = event.data
		if (!connectResultOrigin(event.origin, window.location.origin)) return
		if (event.source !== connectPopup) return

		if (data.type == 'success' || data.type == 'error') {
			stopListening()
			processPopupData(data)
		}
	}

	// Where the callback answers when the provider severed the popup's `window.opener`.
	let closeResultChannel: (() => void) | undefined = undefined

	function listenForResult(channel: string) {
		closeResultChannel?.()
		closeResultChannel = listenOAuthChannel(channel, (data) => {
			if (data?.type !== 'success' && data?.type !== 'error') return
			stopListening()
			processPopupData(data)
		})
	}

	function stopListening() {
		window.removeEventListener('message', popupListener)
		closeResultChannel?.()
		closeResultChannel = undefined
	}

	clearStoredOAuthResults()
	onDestroy(stopListening)

	$effect(() => {
		if (!effectiveWorkspace) {
			deployTo = undefined
			return
		}

		WorkspaceService.getDeployTo({ workspace: effectiveWorkspace }).then((x) => {
			deployTo = x.deploy_to
		})
	})

	function processPopupData(data) {
		console.log('Processing oauth popup data')
		if (data.type === 'error') {
			sendUserToast(data.error, true)
			step = 3
		} else if (data.type === 'success') {
			connectClient = data.resource_type
			resourceType = stripSandboxSuffix(connectClient)
			value = data.res.access_token!
			valueToken = data.res
			Object.assign(args, data.res.resource_fields ?? {})
			fillGeneratedDescription()
			step = 5
			// `fillPath` decides the path as surely as express does, so neither stops here.
			if (fillPath || express) {
				path = fillPath ?? `u/${$userStore?.username}/${defaultName}_${new Date().getTime()}`
				next()
			}
		}
	}

	/** Reads what the provider offers; `selectMethod` then sets the grant and its scopes. */
	async function getScopesAndParams() {
		if (workspaceAppService) {
			instanceScopes = registryEntry()?.scopes ?? []
			extra_params = []
			supportsClientCredentials = false
			return
		}
		if (!connects?.includes(connectClient)) {
			// No instance OAuth client: defaults come from the static registry instead.
			instanceScopes = registryEntry()?.scopes ?? []
			extra_params = []
			supportsClientCredentials = registryCcCapable()
			return
		}
		const connect = await OauthService.getOauthConnect({ client: connectClient })
		instanceScopes = connect.scopes ?? []
		extra_params = Object.entries(connect.extra_params ?? {}) as [string, string][]

		/**
		 * The CC flow is offered when the static registry declares it for the
		 * provider, or the admin enabled it on the instance entry (custom
		 * providers)
		 */
		supportsClientCredentials =
			registryCcCapable() || (connect.grant_types?.includes('client_credentials') ?? false)
		// Shared instance credentials: the user connects without entering any creds
		ccInstanceConfigured = connect.client_credentials_configured ?? false
		// Custom provider configured with only a token URL: no popup flow possible
		authCodeUnavailable =
			supportsClientCredentials && !(connect.grant_types?.includes('authorization_code') ?? true)
	}

	async function getResourceTypeInfo() {
		try {
			resourceTypeNotFound = false
			resourceTypeInfo = await ResourceService.getResourceType({
				workspace: effectiveWorkspace,
				path: resourceType
			})
			addResourceTypeDisplayName(resourceTypeInfo)
			const props: Record<string, SchemaProperty> = resourceTypeInfo?.schema?.['properties'] ?? {}
			const newArgsKeys = Object.keys(props).filter((x) => props?.[x]?.type == 'string') ?? []

			const passwords = newArgsKeys.filter((x) => {
				return props?.[x]?.password
			})
			if (linkedSecrets.length === 0) {
				linkedSecrets = computeDefaultLinkedSecrets(resourceType, newArgsKeys, passwords)
			}
		} catch (err) {
			resourceTypeInfo = undefined
			resourceTypeNotFound = true
		}
	}
	export async function next() {
		if (step == 1) {
			linkedSecrets = []
			// The OAuth path fills `resourceFields` into the same map, and fields typed into
			// another type's form before Back would otherwise ride along.
			args = {}
			getResourceTypeInfo()
			// Awaited: the methods offered, and the scopes the popup is built from, come from it.
			await getScopesAndParams()
			selectMethod(enabledMethods[0])
			step = methodStepShown ? 2 : 3
		} else if (step == 2) {
			step = 3
		} else if (step == 3 && !manual) {
			if (useClientCredentials) {
				/**
				 * Client credentials flow: Direct API call to backend
				 * No popup window or user interaction required — the resource-level
				 * credentials are exchanged directly against the token URL
				 */
				try {
					// Trim whitespace from credentials to avoid false negatives
					const trimmedClientId = clientId.trim()
					const trimmedClientSecret = clientSecret.trim()
					const trimmedInstance = ccInstance.trim()
					// Instance-templated providers collect an instance name; the backend
					// builds the host-pinned token URL from it. Other registry providers
					// need no URL input (the token URL comes from the registry).
					const needsInstance = !!ccInstanceMeta

					// Bring-your-own credentials are required unless the provider has
					// shared instance credentials, in which case the exchange runs
					// server-side with those and no input is collected here.
					if (
						!useSharedInstanceCreds &&
						(!trimmedClientId || !trimmedClientSecret || (needsInstance && !trimmedInstance))
					) {
						sendUserToast(
							needsInstance
								? `Client ID, Client Secret and ${ccInstanceMeta?.label} are required for client credentials flow`
								: 'Client ID and Client Secret are required for client credentials flow',
							true
						)
						return
					}

					const tokenResponse = await OauthService.connectClientCredentials({
						workspace: effectiveWorkspace,
						client: connectClient,
						requestBody: useSharedInstanceCreds
							? { scopes: scopes }
							: {
									scopes: scopes,
									cc_client_id: trimmedClientId,
									cc_client_secret: trimmedClientSecret,
									// Instance-templated providers are host-pinned via the instance
									// name; only other providers accept a free-form token URL override.
									...(needsInstance
										? { cc_instance: trimmedInstance }
										: tokenUrl.trim()
											? { cc_token_url: tokenUrl.trim() }
											: {})
								}
					})

					// Process the token response like in popup flow
					value = tokenResponse.access_token!
					valueToken = {
						...tokenResponse,
						grant_type: 'client_credentials' // Mark this token as client_credentials
					}
					fillGeneratedDescription()
					step = 5
					if (fillPath || express) {
						path = fillPath ?? `u/${$userStore?.username}/${defaultName}_${new Date().getTime()}`
						next()
					}
				} catch (error) {
					sendUserToast(
						`Failed to connect with client credentials: ${error.body || error.message}`,
						true
					)
				}
			} else {
				/**
				 * Authorization code flow: Traditional OAuth popup window
				 * Requires user interaction and consent
				 * Opens popup for user to authenticate with OAuth provider
				 */
				let url: string
				let resultChannel = NATIVE_OAUTH_CHANNEL
				if (workspaceAppService) {
					try {
						url = await WorkspaceIntegrationService.generateNativeTriggerServiceConnectUrl({
							workspace: effectiveWorkspace,
							serviceName: workspaceAppService,
							requestBody: { scopes }
						})
					} catch (e: any) {
						sendUserToast(`Could not start the connection: ${e.body ?? e.message}`, true)
						return
					}
				} else {
					const instanceUrl = new URL(
						`/api/oauth/connect/${encodeURIComponent(connectClient)}`,
						window.location.origin
					)
					// An empty `scopes` still overrides the instance's bot scopes.
					instanceUrl.searchParams.append('scopes', useUserToken ? '' : scopes.join('+'))
					if (useUserToken) {
						instanceUrl.searchParams.append('user_scope', scopes.join(','))
					}
					extra_params.forEach(([key, value]) => instanceUrl.searchParams.append(key, value))
					resultChannel = newOAuthChannel()
					instanceUrl.searchParams.set('channel', resultChannel)
					instanceUrl.searchParams.set('opener', window.location.origin)
					url = instanceUrl.toString()
				}
				stopListening()
				window.addEventListener('message', popupListener)
				listenForResult(resultChannel)
				connectPopup = window.open(url, '_blank', 'popup=true')
				step += 1
			}
		} else {
			if (!path) {
				if (step == 3) return
				throw Error('Path is not set')
			}
			// Check if variable paths already exist
			// Reconnecting an OAuth resource fills it at its own path, and its token variable takes
			// the new token and account in place, keeping its sharing.
			let reconnecting = false
			if (!manual || linkedSecrets.length <= 1) {
				const exists = await VariableService.existsVariable({
					workspace: effectiveWorkspace,
					path
				})
				if (exists && !manual && !!valueToken && !!fillPath && path === fillPath) {
					reconnecting = true
				} else if (exists) {
					throw Error(`Variable at path ${path} already exists. Delete it or pick another path`)
				}
			} else {
				for (const secretField of linkedSecrets) {
					const varPath = `${path}_${secretField}`
					const exists = await VariableService.existsVariable({
						workspace: effectiveWorkspace,
						path: varPath
					})
					if (exists) {
						throw Error(
							`Variable at path ${varPath} already exists. Delete it or pick another path`
						)
					}
				}
			}
			let exists = await ResourceService.existsResource({
				workspace: effectiveWorkspace,
				path
			})

			// Filling one names its path up front; anything else reaching an occupied path got
			// there by the user typing it, which is the case worth refusing.
			//
			// The type is checked here and not only by the caller: `fillPath` says "write into
			// this path", and a path says nothing about what lives at it. A workspace resource
			// of another type sitting where the project wanted one of ours would otherwise have
			// its value replaced with credentials for a different provider, while keeping its
			// own type — destroying a working resource that has nothing to do with the import.
			const filling = exists && !!fillPath && path === fillPath
			let occupantValue: Record<string, any> | undefined
			if (filling) {
				// Fails closed. Only a read that succeeds and answers with exactly this type
				// permits the write — a failed read, a missing type, or any other type all
				// refuse. Letting "could not tell" through is how the overwrite this guard
				// exists to stop would happen anyway, on the one occasion the check was needed
				// and could not run.
				let occupantType: string | undefined
				try {
					const occupant = await ResourceService.getResource({
						workspace: effectiveWorkspace,
						path
					})
					occupantType = occupant?.resource_type
					occupantValue = occupant?.value as Record<string, any> | undefined
				} catch (e: any) {
					throw Error(
						`Could not read what is already at ${path} (${e?.body ?? e?.message ?? e}), ` +
							`so it will not be written over. Try again.`
					)
				}
				if (occupantType !== resourceType) {
					throw Error(
						`Resource at path ${path} is ${
							occupantType ? `a ${occupantType} resource` : 'of an unknown type'
						}, not ${resourceType}. Move or rename it, then import again.`
					)
				}
			}
			if (exists && !filling) {
				throw Error(`Resource at path ${path} already exists. Delete it or pick another path`)
			}

			// Per-instance OAuth providers (Snowflake, ServiceNow, …): fill the
			// resource args from the connection's instance, per the registry
			// template's resource_mapping (e.g. ServiceNow -> instance_url:
			// https://{instance}.service-now.com). Bring-your-own carries the instance
			// the user entered in `ccInstance` (raw, possibly a full host); the shared
			// path carries it (already normalized) in the connect entry's extra_params.
			// Prefer the user-entered one so the saved resource matches the exchange.
			const connectTemplate = registryEntryFor(resourceType)?.connect_config_template
			if (connectTemplate?.resource_mapping) {
				const instanceKey = connectTemplate.extra_params_key ?? 'instance'
				let instanceValue = extra_params.find(([key, _]) => key === instanceKey)?.[1] ?? ''
				// Only the bring-your-own exchange used it: one typed before switching method is stale.
				if (method === 'cc_byo' && ccInstance.trim()) {
					const stripSuffix = connectTemplate.strip_suffix as string | undefined
					let v = ccInstance
						.trim()
						.replace(/^https?:\/\//, '')
						.replace(/\/.*$/, '')
					if (stripSuffix && v.endsWith(stripSuffix)) {
						v = v.slice(0, -stripSuffix.length)
					}
					instanceValue = v.replace(/\.+$/, '')
				}
				if (instanceValue) {
					for (const [argField, valueTemplate] of Object.entries(
						connectTemplate.resource_mapping as Record<string, string>
					)) {
						args[argField] = valueTemplate.replaceAll('{instance}', instanceValue)
					}
				}
			}

			let accountData: any = undefined
			// A workspace app's token keeps an account even when it never expires (GitHub): the
			// account records the app, which a reconnect must go through again. It never refreshes.
			if (valueToken?.expires_in != undefined || (valueToken && workspaceAppService)) {
				accountData = {
					refresh_token: valueToken.refresh_token ?? '',
					expires_in: valueToken.expires_in ?? 100 * 365 * 24 * 3600,
					// A workspace app's token refreshes through the app, found by its service.
					client: workspaceAppService ?? connectClient,
					is_workspace_integration: !!workspaceAppService,
					grant_type: valueToken.grant_type || 'authorization_code'
				}

				// Store scopes so token refresh uses the same scopes
				if (scopes.length > 0) {
					accountData.scopes = scopes
				}

				// Client-credentials accounts are self-contained: the refresh worker
				// re-exchanges using only what is stored on the account row. With
				// shared instance credentials the backend copies them onto the row,
				// so nothing is sent from here.
				if (useClientCredentials && !useSharedInstanceCreds) {
					accountData.cc_client_id = clientId.trim()
					accountData.cc_client_secret = clientSecret.trim()
					// Instance-templated providers send an instance name; the backend
					// resolves and stores the host-pinned token URL. Other providers may
					// send an optional token URL override (stored for refresh); without
					// it the token URL comes from the registry/instance config.
					if (ccInstanceMeta) {
						accountData.cc_instance = ccInstance.trim()
					} else if (tokenUrl.trim()) {
						accountData.cc_token_url = tokenUrl.trim()
					}
				}
			}

			// A copy: the form is still mounted and bound to `args` across the awaits below, and
			// puts back the default of any field removed from it.
			const resourceValue = $state.snapshot(args)

			let savedVariableCount = 0
			if (!manual) {
				// A field left blank is absent, not an empty string a consumer reads as a value:
				// the Snowflake executor sends any `database` it finds, empty or not.
				for (const f of resourceFields) {
					if (resourceValue[f] === '' || resourceValue[f] == undefined) {
						delete resourceValue[f]
					}
				}
				// OAuth flow: single secret variable for the token
				if (typeof value == 'string' && value != '' && !value.startsWith('$var:')) {
					savedVariableCount++
					const tokenVariable = {
						path,
						value: value,
						is_secret: true,
						description: emptyString(description) ? `OAuth token for ${resourceType}` : description,
						is_oauth: true,
						ws_specific: wsSpecific
					}
					if (accountData) {
						// Creates the variable with the account it refreshes through, in one transaction,
						// or on reconnect swaps both into the existing variable.
						await OauthService.createAccount({
							workspace: effectiveWorkspace,
							requestBody: { ...accountData, variable: tokenVariable, replace: reconnecting }
						})
					} else if (reconnecting) {
						await VariableService.updateVariable({
							workspace: effectiveWorkspace,
							path,
							requestBody: { value, unlink_account: true }
						})
					} else {
						await VariableService.createVariable({
							workspace: effectiveWorkspace,
							requestBody: tokenVariable
						})
					}
					resourceValue['token'] = `$var:${tokenVariable.path}`
				}
			} else if (linkedSecrets.length === 1) {
				// Single secret: use the resource path as variable name (original behavior)
				const secretField = linkedSecrets[0]
				const v = args[secretField]
				if (typeof v == 'string' && v != '' && !v.startsWith('$var:')) {
					savedVariableCount++
					await VariableService.createVariable({
						workspace: effectiveWorkspace,
						requestBody: {
							path,
							value: v,
							is_secret: true,
							description: emptyString(description) ? `Token for ${resourceType}` : description,
							is_oauth: false,
							ws_specific: wsSpecific
						}
					})
					resourceValue[secretField] = `$var:${path}`
				}
			} else if (linkedSecrets.length > 1) {
				// Multiple secrets: append _field_name to each variable path
				for (const secretField of linkedSecrets) {
					const v = args[secretField]
					if (typeof v == 'string' && v != '' && !v.startsWith('$var:')) {
						const varPath = `${path}_${secretField}`
						savedVariableCount++
						await VariableService.createVariable({
							workspace: effectiveWorkspace,
							requestBody: {
								path: varPath,
								value: v,
								is_secret: true,
								description: emptyString(description)
									? `${secretField} for ${resourceType}`
									: description,
								is_oauth: false,
								ws_specific: wsSpecific
							}
						})
						resourceValue[secretField] = `$var:${varPath}`
					}
				}
			}

			if (filling) {
				// The stub the import made carries no description, so this is the one chance to
				// give it one; its resource_type and path are already what we want.
				await ResourceService.updateResource({
					workspace: effectiveWorkspace,
					path,
					// A reconnected resource keeps its fields and description; the import's stub has
					// neither.
					requestBody: reconnecting
						? { value: { ...occupantValue, ...resourceValue } }
						: { value: resourceValue, description }
				})
			} else {
				await ResourceService.createResource({
					workspace: effectiveWorkspace,
					requestBody: {
						resource_type: resourceType,
						path,
						value: resourceValue,
						description,
						labels,
						ws_specific: wsSpecific
					}
				})
			}
			// Saving is what "picking a type" means to the hub: reaching step 2 is still
			// browsing. Both branches above count, `filling` included — an imported stub is
			// a type taken into the workspace just the same.
			recordHubResourceTypePick(effectiveWorkspace, resourceType)
			dispatch('refresh', path)
			dispatch('close')
			sendUserToast(
				`Saved resource${savedVariableCount > 0 ? ` and ${savedVariableCount} variable${savedVariableCount > 1 ? 's' : ''}` : ''} path: ${path}`
			)
			step = 1
			resourceType = ''
			connectClient = ''
		}
	}

	export function back() {
		if (!canBackFrom(step)) return
		step = backTarget(step)
		if (step == 1) {
			loadConnects()
			loadResourceTypes()
			// Opened on a specific type, `open()` skipped this; backing out to the browse
			// list is the first time it is needed.
			loadPopularity()
		}
	}

	/** Stepper index of each step: waiting on the exchange still reads as "Connect". */
	let stepIndex = $derived(step <= 3 ? step - 1 : step == 4 ? 2 : 3)
	const STEP_OF_INDEX = [1, 2, 3, 5]

	function goToStep(index: number) {
		const target = STEP_OF_INDEX[index]
		if ((target == 2 && !methodStepShown) || (target == 1 && openedOnType)) return
		while (step > target && canBackFrom(step)) back()
	}

	const dispatch = createEventDispatcher<{ error: string; refresh: string; close: void }>()

	let filteredConnectsManual: { key: string; img?: string; instructions: string[] }[] = $state([])

	let searching = $derived(filter.trim() !== '')

	// Searching, the query owns the order: uFuzzy scores the name and the description as one
	// string, so "google" ranks every type whose description mentions Google alongside the
	// ones named after it — re-sort on which field matched, keeping uFuzzy's order within a
	// tier. Browsing, there is no query to rank against, so popularity orders the list.
	const rank = (items: { key: string }[] | undefined) =>
		items &&
		(searching
			? sortResourceTypesByMatch(
					items,
					filter,
					(x) => x.key,
					(x) => resourceTypeDescriptions[x.key]
				)
			: // Both signals are keyed by resource type, and a sandbox client is a second row
				// against one (`salesforce_sandbox` saves a `salesforce`), so it ranks on the
				// parent's popularity. Its own key still breaks the tie the pair then have, or
				// the two would order arbitrarily.
				[...items].sort(
					(a, b) =>
						popularity(stripSandboxSuffix(a.key), stripSandboxSuffix(b.key)) ||
						a.key.localeCompare(b.key)
				))
	let rankedConnectsManual = $derived(
		rank(filteredConnectsManual) as typeof filteredConnectsManual | undefined
	)

	/** One row per provider: every resource type, plus the instance OAuth clients no type is
	 * named after (a `_sandbox` client, a custom provider). How to connect is picked after. */
	let typeItems = $derived.by(() => {
		const types = connectsManual
		const clients: string[] | undefined = connects
		if (!types || !clients) return undefined
		return [
			...types,
			...clients
				.filter((k) => isSharedConnect(k) && !types.some((x) => x.key == k))
				.map((key) => ({ key, instructions: [] as string[] }))
		]
	})

	// Browsing, the list leads with the workspace's custom types, then the providers the
	// instance has an OAuth client for, then the native database types. Searching, that
	// grouping would outrank the search itself (`ms_sql_server` sorting under `mysql` on "sql"),
	// so the ranked order stands on its own.
	const browseGroup = (key: string) =>
		customResourceTypes.has(key)
			? 0
			: isSharedConnect(key)
				? 1
				: nativeLanguagesCategory.includes(key)
					? 2
					: 3
	// A deprecated type sinks below everything else, searching or browsing: its description
	// names the replacement, which should be the one picked.
	const isDeprecated = (key: string) => (deprecatedResourceTypes.has(key) ? 1 : 0)
	let navItems = $derived(
		[...(rankedConnectsManual ?? [])]
			.sort(
				(a, b) =>
					isDeprecated(a.key) - isDeprecated(b.key) ||
					(searching ? 0 : browseGroup(a.key) - browseGroup(b.key))
			)
			.map((x) => x.key)
	)

	// The list starts undefined and renders skeletons; "nothing found" only means something
	// once it has landed.
	let listsLoaded = $derived(rankedConnectsManual !== undefined && popularityReady)
	const rowDomId = (index: number) => `resource-type-row-${index}`

	const highlight = useListHighlight({
		count: () => navItems.length,
		rowId: rowDomId,
		restingIndex: () => (searching && navItems.length > 0 ? 0 : -1),
		onActivate: (index) => {
			const key = navItems[index]
			if (key) selectType(key)
		},
		activateEnterFrom: [SEARCH_INPUT_ID]
	})

	function onListKeydown(e: KeyboardEvent) {
		if (step !== 1) return
		highlight.onKeydown(e)
	}
</script>

{#if !express}
	<SearchItems
		{filter}
		items={typeItems}
		bind:filteredItems={filteredConnectsManual}
		f={(x) => resourceTypeSearchText(x.key, resourceTypeDescriptions[x.key])}
	/>
	<!-- Only once a provider with a real choice of method is picked: with manual entry as the
	     only way in, the form is the whole flow and a stepper would only add noise. -->
	{#snippet wizardSteps()}
		{#if methodStepShown}
			<div class="shrink-0 mb-6 flex justify-center">
				<Stepper
					tabs={manual
						? ['Resource type', 'Authentication', 'Details']
						: ['Resource type', 'Authentication', 'Connect', 'Save']}
					small
					selectedIndex={stepIndex}
					maxReachedIndex={stepIndex}
					disabledIndices={openedOnType ? [0] : []}
					on:click={(e) => goToStep(e.detail.index)}
				/>
			</div>
		{/if}
	{/snippet}
	{#if step == 1}
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<!-- Arrow keys and Enter are caught here so they work whether the search field or a row
		     holds focus. -->
		<!-- Full height so the rows scroll inside their own box: the search field and the sync
		     button stay put, and the drawer itself never scrolls. -->
		<div
			class="flex flex-col h-full min-h-0"
			onkeydown={onListKeydown}
			onpointermove={highlight.pointerMoved}
		>
			<div class="shrink-0 pb-4">
				<div class="relative w-full">
					<Search class="absolute left-2 top-1/2 -translate-y-1/2 text-tertiary" size={14} />
					<TextInput
						bind:this={searchInput}
						inputProps={{ placeholder: 'Search resource type', id: SEARCH_INPUT_ID }}
						bind:value={filter}
						class="pl-7 text-xs w-full"
					/>
				</div>
			</div>

			{#snippet resourceButton(key: string, index: number)}
				{@const configured = isSharedConnect(key)}
				{#snippet icon()}
					<IconedResourceType name={key} silent width="20px" height="20px" />
				{/snippet}
				{#snippet title()}
					<span class="truncate leading-5">{resourceTypeDisplayName(key)}</span>
					<span class="shrink-0 font-mono text-2xs font-normal text-hint">{key}</span>
					{#if customResourceTypes.has(key)}
						<Badge verySmall class="px-2 shrink-0">Custom</Badge>
					{/if}
					{#if deprecatedResourceTypes.has(key)}
						<Badge verySmall class="px-2 shrink-0">Deprecated</Badge>
					{/if}
					{#if configured && connectsInfo[key].supports_authorization_code}
						<Badge verySmall color="blue" class="px-2 shrink-0">Log in with your account</Badge>
					{/if}
					{#if configured && connectsInfo[key].shares_client_credentials}
						<Badge verySmall color="blue" class="px-2 shrink-0">Preconfigured</Badge>
					{/if}
				{/snippet}
				{#snippet subtitle()}
					{plainDescription(resourceTypeDescriptions[key])}
				{/snippet}
				<!-- `highlighted`: the pointer moves the same highlight the arrow keys move, so
				     the row's own hover is off — two lit rows at once would be ambiguous. -->
				<ListRow
					id={rowDomId(index)}
					aiId={`app-connect-inner-${key}`}
					aiDescription={`Connect to ${key}${configured ? ', which has an instance OAuth client' : ''}`}
					{icon}
					{title}
					subtitle={resourceTypeDescriptions[key] ? subtitle : undefined}
					highlighted={index === highlight.index}
					onMouseEnter={() => highlight.hovered(index)}
					onClick={() => selectType(key)}
				/>
			{/snippet}

			<div class="flex-1 min-h-0 overflow-y-auto">
				{#if searching && listsLoaded && navItems.length === 0}
					<div class="flex flex-col items-center gap-1 py-16 text-center">
						<span class="text-sm text-primary">No resource type matches “{filter.trim()}”</span>
						<span class="text-xs text-secondary">
							Search on the name, the product or what the resource holds — or sync resource types
							with the hub for more.
						</span>
					</div>
				{:else}
					{#if !searching && connectsManual && connectsManual?.length < 10}
						<div class="text-secondary text-xs p-2">
							Resource types have not been synced with the hub
						</div>
					{/if}

					<div class="flex flex-col gap-0.5">
						{#if listsLoaded}
							{#each navItems as key, i}
								{@render resourceButton(key, i)}
							{/each}
						{:else}
							{#each new Array(9) as _}
								<Skeleton layout={[[2]]} />
							{/each}
						{/if}
					</div>
				{/if}
			</div>
			<div class="shrink-0 pt-4">
				<SyncResourceTypes
					onSynced={async () => {
						connectsManual = undefined
						await loadResourceTypes()
						instanceConnects = undefined
						await loadConnects()
					}}
				/>
			</div>
		</div>
	{:else if step == 2}
		{@render wizardSteps()}
		<div class="flex flex-col gap-2" role="radiogroup" aria-label="How to authenticate">
			<h3 class="text-sm font-semibold text-emphasis mb-1">How do you want to connect?</h3>
			{#each methodOptions as opt (opt.method)}
				{@const copy = methodCopy(opt.method, opt.disabled)}
				{#snippet methodBadge()}
					<span class="text-2xs text-secondary font-normal">{copy.grant}</span>
					{#if opt.disabled}
						<Badge verySmall class="px-2">Instance setup needed</Badge>
					{/if}
				{/snippet}
				<RadioCard
					label={copy.label}
					description={copy.description}
					selected={method === opt.method}
					onSelect={() => selectMethod(opt.method)}
					disabled={opt.disabled}
					badge={copy.grant || opt.disabled ? methodBadge : undefined}
				/>
			{/each}
		</div>
	{:else if step == 3 && manual}
		{@render wizardSteps()}
		<div class="flex flex-col gap-4">
			{#if !emptyString(resourceTypeInfo?.description)}
				<GfmMarkdown md={urlize(resourceTypeInfo?.description ?? '', 'md')} prose="sm" noPadding />
			{/if}
			<Label label="Path">
				<ResourcePathHint />
				<Path
					bind:error={pathError}
					bind:path
					initialPath={fillPath ?? ''}
					namePlaceholder={resourceType}
					kind="resource"
					workspaceOverride={effectiveWorkspace}
				/>
			</Label>
			<LabelsInput bind:labels class="-mt-5" />
			{#if deployTo}
				<Label
					label="Workspace specific"
					tooltip="Prevents this resource from being deployed to prod/staging"
				>
					<Toggle bind:checked={wsSpecific} />
				</Label>
			{/if}

			{#if apiTokenApps[resourceType]}
				<div class="flex flex-col gap-2">
					<h2 class="text-sm font-semibold text-emphasis">Instructions</h2>
					<ol class="list-decimal pl-5 text-xs text-primary flex flex-col gap-1">
						{#each apiTokenApps[resourceType].instructions as step}
							<li>
								{@html step}
							</li>
						{/each}
					</ol>
				</div>
				{#if apiTokenApps[resourceType].img}
					<div class="mt-4 w-full overflow-hidden">
						<img class="m-auto max-h-60" alt="connect" src={apiTokenApps[resourceType].img} />
					</div>
				{/if}
			{/if}
			{#if resourceType == 'postgresql' || resourceType == 'mysql' || resourceType == 'mongodb'}
				<WhitelistIp />
			{/if}

			<div class="flex flex-col gap-1">
				<label class="inline-flex items-center gap-2" for="resource-description">
					<span class="text-xs font-semibold text-emphasis">Resource description</span>
					<Required required={false} />
					<div class="flex gap-1 items-center">
						<Toggle size="xs" bind:checked={renderDescription} />
						<Pen size={14} />
					</div>
				</label>
				{#if renderDescription}
					<div>
						<div class="flex flex-row-reverse text-2xs text-primary -mt-4">GH Markdown</div>
						<textarea
							id="resource-description"
							use:autosize
							bind:value={description}
							placeholder={'Resource description'}
						></textarea>
					</div>
				{:else if description == undefined || description == ''}
					<div class="text-xs text-primary font-normal">No description provided</div>
				{:else}
					<GfmMarkdown md={description} prose="sm" />
				{/if}
			</div>

			{#if resourceTypeNotFound}
				<div class="flex flex-col gap-2 mb-4">
					<p class="text-red-500 dark:text-red-400 text-xs">
						Resource type '{resourceType}' not found in your workspace
					</p>
					<SyncResourceTypes {resourceType} onSynced={getResourceTypeInfo} />
				</div>
			{/if}
			{#if resourceTypeAlternative}
				<button
					onclick={() =>
						switchToResourceType(
							resourceTypeAlternative.resourceType,
							resourceTypeAlternative.carry
						)}
					class="text-xs font-normal text-accent w-fit -mt-4"
				>
					{resourceTypeAlternative.label}
				</button>
			{/if}
			<!-- The form is a section of its own, not just the next field: it needs more of a break
			from the description than the uniform gap gives. -->
			<div class="mt-2">
				{#key resourceTypeInfo}
					<ApiConnectForm
						bind:linkedSecrets
						bind:description
						{linkedSecretCandidates}
						{resourceType}
						{resourceTypeInfo}
						workspace={effectiveWorkspace}
						onCredentialStored={() => {
							// `forceSecretValue` files a git_repository's `url` in a secret
							// variable, for the URLs that carry a token in them. A GitLab or
							// GitHub App picker's does not: its token is held server-side, so
							// that variable would hold nothing secret, and a GitHub App
							// resource whose `url` is a `$var:` is never approved for
							// non-admin repo_archive reads.
							linkedSecrets = linkedSecrets.filter((f) => f !== 'url')
						}}
						bind:args
						bind:isValid
						onSynced={getResourceTypeInfo}
					/>
				{/key}
			</div>
		</div>
	{:else if step == 3 && !manual}
		{@render wizardSteps()}
		{#if manual == false && resourceType != ''}
			<div class="flex flex-col gap-8">
				<div class="flex flex-col gap-1">
					<h2 class="text-lg font-semibold text-emphasis">{resourceType}</h2>
					<div class="text-primary font-normal text-xs"
						>Create a resource backed by an OAuth connection, whose token is fetched from the
						external services and refreshed automatically if needed before expiration.</div
					>
				</div>

				{#if resourceTypeInfo?.description}
					<GfmMarkdown
						md={urlize(resourceTypeInfo?.description ?? '', 'md')}
						prose="sm"
						noPadding
					/>
				{/if}

				<LabelsInput bind:labels class="-mt-5" />

				{#if useClientCredentials && !useSharedInstanceCreds}
					<form class="flex flex-col gap-6">
						<label class="flex flex-col gap-1">
							<span class="text-xs font-semibold text-emphasis">Client ID</span>
							<TextInput
								bind:value={clientId}
								inputProps={{ placeholder: 'Enter OAuth client ID', required: true }}
							/>
						</label>
						<label class="flex flex-col gap-1">
							<span class="text-xs font-semibold text-emphasis">Client secret</span>
							<TextInput
								inputProps={{
									type: 'password',
									placeholder: 'Enter OAuth client secret',
									required: true
								}}
								bind:value={clientSecret}
							/>
						</label>
						{#if ccInstanceMeta}
							<label class="flex flex-col gap-1">
								<span class="text-xs font-semibold text-emphasis">{ccInstanceMeta.label}</span>
								<div class="text-xs text-secondary font-normal">
									Used to build this provider's token endpoint, stored with the connection for
									automatic token refresh
								</div>
								<TextInput
									inputProps={{ placeholder: ccInstanceMeta.placeholder, required: true }}
									bind:value={ccInstance}
								/>
							</label>
						{:else}
							<label class="flex flex-col gap-1">
								<span class="text-xs font-semibold text-emphasis"
									>Token URL override (optional)</span
								>
								<div class="text-xs text-secondary font-normal">
									Override the provider's token endpoint for this resource, stored with the
									connection and reused on token refresh
								</div>
								<TextInput
									inputProps={{
										type: 'url',
										placeholder: 'https://provider.example.com/oauth/token'
									}}
									bind:value={tokenUrl}
								/>
							</label>
						{/if}
					</form>
				{/if}

				<div class="flex flex-col gap-1">
					<h3 class="text-xs font-semibold text-emphasis">Scopes</h3>
					<OauthScopes bind:scopes options={scopeOptions} />
				</div>
			</div>
		{/if}
	{:else if step == 4 && !manual && !express}
		{@render wizardSteps()}
		{#if useClientCredentials}
			<span class="text-xs text-primary font-normal"> Connecting with client credentials... </span>
		{:else}
			<span class="text-xs text-primary font-normal"> Finish connection in popup window </span>
		{/if}
	{:else}
		{@render wizardSteps()}
		<Label label="Path">
			<Path
				initialPath=""
				namePlaceholder={defaultName}
				bind:error={pathError}
				bind:path
				kind="resource"
				workspaceOverride={effectiveWorkspace}
			/>
		</Label>
		<LabelsInput bind:labels class="-mt-5" />
		{#if deployTo}
			<Label
				label="Workspace specific"
				tooltip="Prevents this resource from being deployed to prod/staging"
			>
				<Toggle bind:checked={wsSpecific} />
			</Label>
		{/if}
		<!-- Not for express or `fillPath`, which save as soon as the token arrives: the fields
	     are then filled by editing the resource. -->
		{#if step == 5 && !manual && !express && !fillPath && resourceFields.length > 0}
			<Label
				label="Connection details"
				tooltip="Saved on the resource with the token, and editable later"
				class="mt-6"
			>
				<SchemaForm onlyMaskPassword noDelete schema={resourceFieldsSchema} bind:args />
			</Label>
		{/if}
		{#if apiTokenApps[resourceType] || !manual}
			<ul class="mt-6">
				<li class="text-xs text-primary font-normal">
					1. A secret variable containing the {apiTokenApps[resourceType]?.linkedSecret ?? 'token'}
					<span class="font-semibold text-emphasis">{truncateRev(value, 5, '*****')}</span>
					will be stored a
					<span class="font-mono whitespace-nowrap text-emphasis">{path}</span>.
				</li>
				<li class="mt-2 text-xs text-primary font-normal">
					2. The resource containing that token will be stored at the same path <span
						class="font-mono whitespace-nowrap text-emphasis">{path}</span
					>. The Variable and Resource will be "linked together", they will be deleted and renamed
					together.
				</li></ul
			>
		{/if}
	{/if}
{/if}
