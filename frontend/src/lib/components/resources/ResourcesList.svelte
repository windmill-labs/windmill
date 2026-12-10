<script lang="ts">
	import { getLocalDraftHint } from '$lib/localDraftHints.svelte'
	import { page } from '$app/state'
	import oauthConnectRegistry from '$oauth_connect_registry'
	import {
		NATIVE_TRIGGER_SERVICES,
		serviceForResourceType
	} from '$lib/components/triggers/native/utils'
	import { isNewTabClick } from '$lib/navigation'
	import AppConnect from '$lib/components/AppConnectDrawer.svelte'
	import McpConnect from '$lib/components/mcp/McpConnect.svelte'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import CenteredPage from '$lib/components/CenteredPage.svelte'
	import { Alert, Badge, Button, EmptyState, Skeleton, Tab, TabFade } from '$lib/components/common'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import Drawer from '$lib/components/common/drawer/Drawer.svelte'
	import DrawerContent from '$lib/components/common/drawer/DrawerContent.svelte'
	import Tabs from '$lib/components/common/tabs/Tabs.svelte'
	import DeployWorkspaceDrawer from '$lib/components/DeployWorkspaceDrawer.svelte'
	import Dropdown from '$lib/components/DropdownV2.svelte'
	import IconedResourceType from '$lib/components/IconedResourceType.svelte'
	import PageHeader from '$lib/components/PageHeader.svelte'
	import Popover from '$lib/components/Popover.svelte'
	import Required from '$lib/components/Required.svelte'
	import { resourceTypesStore } from '$lib/components/resourceTypesStore'
	import SchemaViewer from '$lib/components/SchemaViewer.svelte'
	import FilterSearchbar, {
		hasActiveFilters,
		useUrlSyncedFilterInstance,
		type FilterInstanceRec
	} from '$lib/components/FilterSearchbar.svelte'
	import { buildResourcesFilterSchema } from '$lib/components/resources/resourcesFilter'
	import { buildResourceTypesFilterSchema } from '$lib/components/resources/resourceTypesFilter'
	import {
		resourceTypeSearchText,
		setResourceTypeDisplayNames,
		sortResourceTypesByMatch
	} from '$lib/components/resourceTypeDisplay'
	import SharedBadge from '$lib/components/SharedBadge.svelte'
	import DraftBadge from '$lib/components/DraftBadge.svelte'
	import InheritedLabels from '$lib/components/InheritedLabels.svelte'
	import ShareModal from '$lib/components/ShareModal.svelte'
	import SupabaseConnect from '$lib/components/SupabaseConnect.svelte'
	import SyncResourceTypes from '$lib/components/SyncResourceTypes.svelte'
	import Cell from '$lib/components/table/Cell.svelte'
	import DataTable from '$lib/components/table/DataTable.svelte'
	import Head from '$lib/components/table/Head.svelte'
	import Row from '$lib/components/table/Row.svelte'
	import Toggle from '$lib/components/Toggle.svelte'
	import Tooltip from '$lib/components/Tooltip.svelte'
	import type { ResourceType, WorkspaceDeployUISettings } from '$lib/gen'
	import { OauthService, ResourceService, WorkspaceService, type ListableResource } from '$lib/gen'
	import { enterpriseLicense } from '$lib/stores'
	import { sendUserToast } from '$lib/toast'
	import { useEditRights } from '$lib/operatorWriteRights'
	import {
		classNames,
		debounce,
		emptySchema,
		removeMarkdown,
		truncate,
		validateFileExtension
	} from '$lib/utils'
	import { latestRequest } from '$lib/utils/latestRequest'
	import { isDeployable, ALL_DEPLOYABLE } from '$lib/utils_deployable'

	import { convert } from '@redocly/json-to-json-schema'
	import {
		Boxes,
		Braces,
		Building,
		Circle,
		Database,
		FileUp,
		Link,
		Palette,
		Pen,
		Plug,
		Plus,
		RotateCw,
		Save,
		SearchX,
		Trash,
		UserPlus,
		Zap
	} from 'lucide-svelte'
	import { onMount, untrack } from 'svelte'
	import autosize from '$lib/autosize'
	import ResourceEditorDrawer from '$lib/components/ResourceEditorDrawer.svelte'
	import {
		agentEditorTarget,
		closeAgentEditor,
		openAgentEditor
	} from '$lib/components/flows/agentEditorStore.svelte'
	import { copilotInfo } from '$lib/aiStore'
	import {
		clearPageDrawerAnchor,
		setPageDrawerAnchor
	} from '$lib/components/sessions/pageDrawerSession'
	import { useHostedPage } from '$lib/components/hostedPage'
	import { RESOURCES_PATH } from '$lib/components/sessions/previewPaths'
	import GfmMarkdown from '$lib/components/GfmMarkdown.svelte'
	import ExploreAssetButton, { assetCanBeExplored } from '$lib/components/ExploreAssetButton.svelte'
	import NoDirectDeployAlert from '$lib/components/NoDirectDeployAlert.svelte'
	import {
		useOperatingWorkspace,
		useOperatingUser
	} from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const editRights = useEditRights()
	const hosted = useHostedPage()

	type ResourceW = ListableResource & { marked?: string }

	let cacheResources: ResourceW[] | undefined = $state()
	let stateResources: ResourceW[] | undefined = $state()
	let themeResources: ResourceW[] | undefined = $state()
	let mcpResources: ResourceW[] | undefined = $state()
	let resources: ResourceW[] | undefined = $state()
	let resourceTypes: ResourceType[] | undefined = $state()
	// undefined while the counts are unknown (not loaded, or the request failed), so a type is
	// never shown as having 0 resources it was not counted for
	let resourceCounts: Record<string, number> | undefined = $state(undefined)
	let tab = $state<'workspace' | 'mcp' | 'types' | 'states' | 'cache' | 'theme'>('workspace')

	// Rarely opened, so kept behind a menu: the strip stays readable on a narrow screen.
	const MORE_TABS = [
		{
			value: 'states',
			label: 'States',
			tooltip:
				'States are actually resources (but excluded from the Workspace tab for clarity). States are used by scripts to keep data persistent between runs of the same script by the same trigger (schedule or user)'
		},
		{
			value: 'cache',
			label: 'Cache',
			tooltip:
				"Cached results are actually resources (but excluded from the Workspace tab for clarity). Cache are used by flows's step to cache result to avoid recomputing unnecessarily"
		},
		{
			value: 'theme',
			label: 'Theme',
			tooltip:
				'Themes are actually resources (but excluded from the Workspace tab for clarity). They are CSS for the legacy low-code app editor only, and are added from the CSS panel of an app rather than from this page.'
		}
	] as const
	const moreTab = $derived(MORE_TABS.find((t) => t.value === tab))

	function selectTab(next: typeof tab) {
		tab = next
		if (next == 'mcp') {
			loading.mcp = true
			loadMcp()
		} else if (next == 'cache') {
			loading.cache = true
			loadCache()
		} else if (next == 'states') {
			loading.states = true
			loadState()
		} else if (next == 'theme') {
			loading.theme = true
			loadTheme()
		}
	}
	let currentResources = $derived(
		tab == 'mcp'
			? mcpResources
			: tab == 'cache'
				? cacheResources
				: tab == 'states'
					? stateResources
					: tab == 'theme'
						? themeResources
						: resources
	)

	let resourceTypeViewer: Drawer | undefined = $state(undefined)
	let resourceTypeViewerObj = $state({
		rt: '',
		description: '',
		schema: emptySchema(),
		formatExtension: undefined as string | undefined,
		isFileset: false
	})

	let resourceTypeDrawer: Drawer | undefined = $state(undefined)
	let editResourceTypeDrawer: Drawer | undefined = $state(undefined)
	let newResourceType = $state({
		name: '',
		schema: emptySchema(),
		description: '',
		formatExtension: undefined as string | undefined,
		isFileset: undefined as boolean | undefined
	})
	let isNewResourceTypeNameValid: boolean = $state(false)
	let resourceTypeNameExists: boolean = $state(false)

	let editResourceType = $state({
		name: '',
		schema: emptySchema(),
		description: '',
		formatExtension: undefined as string | undefined,
		isFileset: false
	})
	let editResourceTypeOriginalKeys: string[] = $state([])
	let editResourceTypeRemovesKeys = $derived(
		editResourceTypeOriginalKeys.some((k) => !(k in (editResourceType.schema?.properties ?? {})))
	)
	let resourceEditor: ResourceEditorDrawer | undefined = $state(undefined)

	/** An `ai_agent` gets the agent editor rather than the generic resource form, which would
	 *  render its configuration as raw JSON. Both write the same resource draft, so the choice is
	 *  presentational and either can open a path the other left a draft at. */
	function openResourceEditor(path: string, resourceType: string | undefined) {
		if (hosted) {
			hosted.openItem(path)
			return
		}
		if (resourceType === 'ai_agent') {
			// The generic editor anchors itself from `initEdit`; this one has to, or the URL, a
			// refresh, and the AI session's idea of where you are all miss the open agent. Claim the
			// hash first so the deep-link effect does not treat our own write as a new navigation.
			handledHash = `#/resource/${path}`
			// One row at a time: the hash can retarget from a resource to an agent, and the two
			// editors are separate overlays that would otherwise stack, the older one surfacing again
			// when the newer is closed.
			resourceEditor?.close?.({ keepAnchor: true })
			openAgentEditor({ path })
			setPageDrawerAnchor(RESOURCES_PATH, path)
		} else {
			closeAgentEditor()
			resourceEditor?.initEdit?.(path)
		}
	}

	function openResourceTypeViewer(name: string) {
		const rt = resourceTypes?.find((rt) => rt.name === name)
		if (!rt) {
			sendUserToast(`Resource type ${name} not found in workspace.`, true)
			return
		}
		resourceTypeViewerObj = {
			rt: rt.name,
			//@ts-ignore
			schema: rt.schema,
			description: rt.description ?? '',
			formatExtension: rt.format_extension,
			isFileset: rt.is_fileset ?? false
		}
		resourceTypeViewer?.openDrawer?.()
	}
	let shareModal: ShareModal | undefined = $state(undefined)
	let appConnect: AppConnect | undefined = $state(undefined)
	let mcpConnectDrawer: Drawer | undefined = $state(undefined)
	let supabaseConnect: SupabaseConnect | undefined = $state(undefined)
	let deleteConfirmedCallback: (() => void) | undefined = $state(undefined)
	let reconnectConfirm: { path: string; reconnect: () => void } | undefined = $state(undefined)
	let deleteIsLinked = $state(false)
	let deletePath = $state('')
	let loading = $state({
		workspace: true,
		mcp: false,
		cache: false,
		states: false,
		theme: false,
		types: true
	})

	// Filter suggestions describe the list on screen, not whichever list answered last.
	let suggestedFrom = $derived(currentResources ?? [])
	let allPaths = $derived(Array.from(new Set(suggestedFrom.map((x) => x.path))).sort())
	let allResourceTypes = $derived(
		Array.from(new Set(suggestedFrom.map((x) => x.resource_type))).sort()
	)
	let allOwners = $derived(
		Array.from(new Set(suggestedFrom.map((x) => x.path.split('/').slice(0, 2).join('/')))).sort()
	)
	let allLabels = $derived(
		Array.from(
			new Set(suggestedFrom.flatMap((x) => [...(x.labels ?? []), ...(x.inherited_labels ?? [])]))
		).sort()
	)

	let showCreateButtons = $state(false)

	// FilterSearchbar setup
	let userFoldersFilterType = $derived(
		operatingUser.current?.is_super_admin && operatingUser.current.username.includes('@')
			? 'only f/*'
			: operatingUser.current?.is_admin || operatingUser.current?.is_super_admin
				? 'u/username and f/*'
				: undefined
	)
	let resourcesFilterSchema = $derived(
		buildResourcesFilterSchema({
			paths: allPaths,
			resourceTypes: allResourceTypes,
			owners: allOwners,
			labels: allLabels,
			showUserFoldersFilter: userFoldersFilterType !== undefined,
			userFoldersLabel:
				userFoldersFilterType === 'only f/*'
					? 'Only f/*'
					: `Only u/${operatingUser.current?.username} and f/*`
		})
	)
	let filters = useUrlSyncedFilterInstance(untrack(() => resourcesFilterSchema))
	// A link can carry the user folders filter to someone it is not offered to, where it would sit
	// set with no chip to clear it. Dropped only once a user is actually known: `resolved` also
	// holds for a lookup that came back with nobody.
	$effect(() => {
		if (!operatingUser.resolved($operatingWorkspace) || !operatingUser.current) return
		if (userFoldersFilterType !== undefined) return
		if (!filters.val.user_folders_only) return
		untrack(() => {
			const { user_folders_only: _, ...rest } = filters.val
			filters.val = rest
		})
	})
	let itemFolders = $derived(
		Array.from(
			new Set(
				suggestedFrom
					.map((x) => x.path.split('/').slice(0, 2).join('/'))
					.filter((x) => x.startsWith('f/'))
			)
		)
			.sort()
			.map((f) => f.replace(/^f\//, ''))
	)
	let resourceTypesFilterSchema = buildResourceTypesFilterSchema()
	let resourceTypesFilters: {
		val: Partial<FilterInstanceRec<typeof resourceTypesFilterSchema>>
	} = $state({ val: {} })
	let filteredResourceTypes = $derived.by(() => {
		if (!resourceTypes) return resourceTypes
		const f = resourceTypesFilters.val
		// Bare search covers name and description together, like the add-resource drawer --
		// `gdrive` is only findable as "google" through its description. The `name:` and
		// `description:` facets stay scoped to their own field.
		const defaultSearch = f._default_?.trim().toLowerCase()
		const nameSearch = f.name?.toLowerCase()
		const descSearch = f.description?.toLowerCase()
		if (!defaultSearch && !nameSearch && !descSearch) return resourceTypes
		const matched = resourceTypes.filter((rt) => {
			if (
				defaultSearch &&
				!resourceTypeSearchText(rt.name, rt.description).toLowerCase().includes(defaultSearch)
			)
				return false
			if (nameSearch && !rt.name.toLowerCase().includes(nameSearch)) return false
			if (descSearch && !(rt.description ?? '').toLowerCase().includes(descSearch)) return false
			return true
		})
		return sortResourceTypesByMatch(
			matched,
			defaultSearch ?? '',
			(rt) => rt.name,
			(rt) => rt.description
		)
	})

	let folderPresets = $derived([
		...itemFolders.map((f) => ({ name: `f/${f}`, value: `path_start:\\ f/${f}/` })),
		...allLabels.map((l) => ({ name: l, value: `label:\\ ${l}` })),
		...(!resourcesFilterSchema.user_folders_only.hidden
			? [
					{
						name: resourcesFilterSchema.user_folders_only.label ?? '?',
						value: 'user_folders_only:\\ true'
					}
				]
			: [])
	])

	// One per list: shared, the workspace list loaded in the background would drop the reply of
	// the tab being viewed.
	const loads = {
		workspace: latestRequest(),
		mcp: latestRequest(),
		cache: latestRequest(),
		states: latestRequest(),
		theme: latestRequest(),
		types: latestRequest(),
		counts: latestRequest()
	}

	// Not part of loadResources, which every filter change re-runs: the counts are of the whole
	// workspace and only move when the workspace changes or a resource is created or deleted.
	function loadResourceCounts(): void {
		const isLatestCount = loads.counts.start()
		ResourceService.listResourceCountsByType({ workspace: $operatingWorkspace! })
			.then(
				(counts) => Object.fromEntries(counts.map((c) => [c.resource_type, c.count])),
				() => undefined
			)
			.then((counts) => {
				if (isLatestCount()) resourceCounts = counts
			})
	}

	async function loadResourcesAndCounts(): Promise<void> {
		loadResourceCounts()
		if (tab == 'mcp') loadMcp()
		await loadResources()
	}

	async function loadResources(): Promise<void> {
		const result = await loadResourceInternal('workspace', undefined, 'cache,state,app_theme')
		if (result) resources = result
	}

	async function loadMcp(): Promise<void> {
		const result = await loadResourceInternal('mcp', 'mcp', undefined)
		if (result) mcpResources = result
	}

	async function loadCache(): Promise<void> {
		const result = await loadResourceInternal('cache', 'cache', undefined)
		if (result) cacheResources = result
	}

	async function loadState(): Promise<void> {
		const result = await loadResourceInternal('states', 'state', undefined)
		if (result) stateResources = result
	}

	async function loadTheme(): Promise<void> {
		const result = await loadResourceInternal('theme', 'app_theme', undefined)
		if (result) themeResources = result
	}

	async function loadResourceInternal(
		list: 'workspace' | 'mcp' | 'cache' | 'states' | 'theme',
		resourceType: string | undefined,
		resourceTypeExclude: string | undefined
	): Promise<ResourceW[] | undefined> {
		const isLatest = loads[list].start()
		const currentFilters = filters.val

		// Build API parameters from filters.
		// `includeDraftOnly` surfaces per-user drafts at paths that have
		// no deployed resource — appended server-side when no narrowing
		// filter is set, so the user sees AI-agent-created drafts on
		// the home page.
		const apiParams: any = {
			workspace: $operatingWorkspace!,
			resourceTypeExclude,
			resourceType: resourceType || (currentFilters.resource_type as string | undefined),
			includeDraftOnly: true
		}

		if (currentFilters.path) {
			// path filter can be comma-separated for multiple values
			apiParams.path = currentFilters.path
		}
		if (currentFilters.path_start) {
			apiParams.pathStart = currentFilters.path_start
		}
		if (currentFilters.description) {
			apiParams.description = currentFilters.description
		}
		if (currentFilters.value) {
			apiParams.value = currentFilters.value
		}
		if (currentFilters.owner) {
			// pathStart is a LIKE prefix: without the slash f/ops would also match f/ops_eu, and an
			// unescaped _ (Postgres' default LIKE escape is \) would match any character.
			apiParams.pathStart = currentFilters.owner.replace(/[\\%_]/g, '\\$&') + '/'
		}
		if (currentFilters._default_) {
			apiParams.broadFilter = currentFilters._default_
		}
		if (currentFilters.label) {
			apiParams.label = currentFilters.label
		}

		const result = await ResourceService.listResource(apiParams)
		if (!isLatest()) return undefined
		loading[list] = false
		return result
	}

	async function loadResourceTypes(): Promise<void> {
		const isLatest = loads.types.start()
		const rows = await ResourceService.listResourceType({ workspace: $operatingWorkspace! })
		if (!isLatest()) return
		setResourceTypeDisplayNames(rows)
		resourceTypes = rows
		loading.types = false
	}

	async function deleteResource(path: string, account?: number): Promise<void> {
		if (account) {
			OauthService.disconnectAccount({ workspace: $operatingWorkspace!, id: account })
		}
		// The response names the linked variables that went with it, which nothing else on the
		// page would show.
		sendUserToast(await ResourceService.deleteResource({ workspace: $operatingWorkspace!, path }))
		reload()
	}

	async function addResourceType(): Promise<void> {
		if (!newResourceType.isFileset) {
			if (newResourceType.formatExtension === '') {
				throw new Error('Invalid empty file extension (make sure it is selected)')
			}
			if (!validateFileExtension(newResourceType.formatExtension ?? 'txt')) {
				throw new Error('Invalid file extension')
			}
		}
		await ResourceService.createResourceType({
			workspace: $operatingWorkspace!,
			requestBody: {
				name: (disableCustomPrefix ? '' : 'c_') + newResourceType.name,
				schema: newResourceType.schema,
				description: newResourceType.description,
				format_extension: newResourceType.formatExtension,
				is_fileset: newResourceType.isFileset
			}
		})
		resourceTypeDrawer?.closeDrawer?.()
		sendUserToast('Resource type created')
		loadResourceTypes()
		$resourceTypesStore = undefined
	}

	async function updateResourceType(): Promise<void> {
		await ResourceService.updateResourceType({
			workspace: $operatingWorkspace!,
			path: editResourceType.name,
			requestBody: {
				schema: editResourceType.schema,
				description: editResourceType.description
			}
		})
		editResourceTypeDrawer?.closeDrawer?.()
		sendUserToast('Resource type updated')
		loadResourceTypes()
	}

	async function handleDeleteResourceType(name: string) {
		try {
			await ResourceService.deleteResourceType({ workspace: $operatingWorkspace!, path: name })
			loadResourceTypes()
		} catch (err) {
			if (err.status === 400 && err.body.includes('foreign key')) {
				sendUserToast(
					`Could not delete resource type because there are resources attached to it. Delete resources using this type first.`,
					true
				)
			} else {
				sendUserToast(`Could not delete resource type: ${err?.body || err}`, true)
			}
		}
	}

	const startNewType = () => {
		// Find a unique name by checking for duplicates and appending a number
		const baseName = 'my_resource_type'
		let uniqueName = baseName
		let counter = 2

		// Check if the base name or numbered variants exist
		while (true) {
			const fullName = (disableCustomPrefix ? '' : 'c_') + uniqueName
			const exists = resourceTypes?.some((rt) => rt.name === fullName) ?? false

			if (!exists) {
				break
			}

			uniqueName = `${baseName}_${counter}`
			counter++
		}

		newResourceType = {
			name: uniqueName,
			schema: emptySchema(),
			description: '',
			formatExtension: undefined,
			isFileset: undefined
		}
		validateResourceTypeName()

		resourceTypeDrawer?.openDrawer?.()
	}

	async function startEditResourceType(name: string) {
		const rt = await ResourceService.getResourceType({
			workspace: $operatingWorkspace!,
			path: name
		})
		editResourceType = {
			name: rt.name,
			schema: rt.schema as any,
			description: rt.description ?? '',
			formatExtension: rt.format_extension,
			isFileset: rt.is_fileset ?? false
		}
		editResourceTypeOriginalKeys = Object.keys((rt.schema as any)?.properties ?? {})
		editResourceTypeDrawer?.openDrawer?.()
	}

	onMount(() => {
		// Redirect targets of this route's own connect flows, never a host's.
		if (hosted) return
		const callback = page.url.searchParams.get('callback')
		if (callback == 'supabase_wizard') {
			supabaseConnect?.open?.()
		}

		if (page.url.searchParams.get('connect_mcp')) {
			selectTab('mcp')
			mcpConnectDrawer?.openDrawer?.()
		}

		const connect_app = page.url.searchParams.get('connect_app')
		if (connect_app) {
			const rt = connect_app ?? undefined
			if (rt == 'undefined') {
				appConnect?.open?.()
			} else {
				appConnect?.open?.(rt)
			}
		}
	})

	function openInferrer(): void {
		inferrer?.openDrawer?.()
	}

	let disableCustomPrefix = $state(false)

	let inferrer: Drawer | undefined = $state(undefined)
	let inferrerJson = $state('')

	function inferJson(): void {
		try {
			newResourceType.schema = {
				$schema: undefined,
				required: [],
				properties: {},
				...convert(JSON.parse(inferrerJson))
			}
		} catch (e) {
			sendUserToast(`Invalid JSON: ${e}`, true)
		}
		inferrer?.closeDrawer?.()
	}
	let deploymentDrawer: DeployWorkspaceDrawer | undefined = $state(undefined)

	async function reload() {
		loading.types = true
		loadResourceCounts()
		if (tab == 'mcp') {
			loading.mcp = true
			await loadMcp()
		} else if (tab == 'cache') {
			loading.cache = true
			await loadCache()
		} else if (tab == 'states') {
			loading.states = true
			await loadState()
		} else if (tab == 'theme') {
			loading.theme = true
			await loadTheme()
		} else {
			loading.workspace = true
			await loadResources()
		}
		await loadResourceTypes()
	}

	let deployUiSettings: WorkspaceDeployUISettings | undefined = $state(undefined)

	async function getDeployUiSettings() {
		if (!$enterpriseLicense) {
			deployUiSettings = ALL_DEPLOYABLE
			return
		}
		let settings = await WorkspaceService.getPublicSettings({ workspace: $operatingWorkspace! })
		deployUiSettings = settings.deploy_ui ?? ALL_DEPLOYABLE
	}
	getDeployUiSettings()

	function validateResourceTypeName() {
		const snakeCaseRegex = /^[a-z0-9]+(_[a-z0-9]+)*$/
		isNewResourceTypeNameValid = snakeCaseRegex.test(newResourceType.name)
		checkResourceTypeNameExists.debounced()
	}

	const checkResourceTypeNameExists = debounce(() => {
		if (!newResourceType.name) {
			resourceTypeNameExists = false
			return
		}
		const fullName = (disableCustomPrefix ? '' : 'c_') + newResourceType.name
		resourceTypeNameExists = resourceTypes?.some((rt) => rt.name === fullName) ?? false
	}, 300)

	// Re-check when prefix setting changes
	$effect(() => {
		if (disableCustomPrefix !== undefined) {
			checkResourceTypeNameExists.debounced()
		}
	})

	function toSnakeCase() {
		newResourceType.name = newResourceType.name
			.replace(/([a-z0-9])([A-Z])/g, '$1_$2')
			.replace(/[\W]+/g, '_')
			.replace(/_+/g, '_')
			.replace(/^_+|_+$/g, '')
			.toLowerCase()
		validateResourceTypeName()
	}

	let resourceNameToFileExtMap: Record<string, string> | undefined = undefined
	let resourceNameToIsFilesetMap: Record<string, boolean> | undefined = undefined

	let loadingResourceNameToFileExt = false
	async function loadResourceNameToFileExtMap() {
		if (resourceNameToFileExtMap != undefined) return
		if (loadingResourceNameToFileExt) {
			while (resourceNameToFileExtMap == undefined) {
				console.log('waiting for resourceNameToFileExtMap')
				await new Promise((resolve) => setTimeout(resolve, 100))
			}
			return
		}
		loadingResourceNameToFileExt = true
		try {
			const raw = (await ResourceService.fileResourceTypeToFileExtMap({
				workspace: $operatingWorkspace!
			})) as Record<string, string | { format_extension: string | null; is_fileset: boolean }>
			resourceNameToFileExtMap = {}
			resourceNameToIsFilesetMap = {}
			for (const [k, v] of Object.entries(raw)) {
				if (typeof v === 'string') {
					resourceNameToFileExtMap[k] = v
					resourceNameToIsFilesetMap![k] = false
				} else {
					if (v.format_extension) {
						resourceNameToFileExtMap[k] = v.format_extension
					}
					resourceNameToIsFilesetMap![k] = v.is_fileset ?? false
				}
			}
		} catch (e) {
			console.error('Error loading resourceNameToFileExtMap', e)
		} finally {
			loadingResourceNameToFileExt = false
		}
	}

	function resourceNameToFileExt(resourceName: string): string | undefined {
		return resourceNameToFileExtMap?.[resourceName]
	}

	function resourceNameIsFileset(resourceName: string): boolean {
		return resourceNameToIsFilesetMap?.[resourceName] ?? false
	}

	// Eagerly load the map
	loadResourceNameToFileExtMap()

	// Filter resources client-side for user folder filtering (admin feature)
	let filteredItems = $derived.by(() => {
		let items = currentResources
		if (filters.val.user_folders_only && items) {
			items = items.filter((item) => {
				if (userFoldersFilterType === 'only f/*') return item.path.startsWith('f/')
				if (userFoldersFilterType === 'u/username and f/*')
					return (
						item.path.startsWith('f/') ||
						item.path.startsWith(`u/${operatingUser.current?.username}/`)
					)
				return true
			})
		}
		return items
	})

	// Reload resources when filters change
	$effect(() => {
		filters.val
		if ($operatingWorkspace) {
			untrack(() => {
				if (tab === 'workspace') {
					loadResources()
				} else if (tab === 'mcp') {
					loadMcp()
				} else if (tab === 'theme') {
					loadTheme()
				} else if (tab === 'cache') {
					loadCache()
				} else if (tab === 'states') {
					loadState()
				}
			})
		}
	})
	$effect(() => {
		if ($operatingWorkspace) {
			untrack(() => {
				// The effect above loads the open tab only; no list may keep the previous
				// workspace's rows behind another tab. The others reload when reopened, so they are
				// emptied, and a load still in flight for them is superseded so it cannot refill them.
				resourceCounts = undefined
				loadResourceCounts()
				if (tab !== 'workspace') loadResources()
				if (tab !== 'mcp') {
					loads.mcp.start()
					mcpResources = undefined
				}
				if (tab !== 'cache') {
					loads.cache.start()
					cacheResources = undefined
				}
				if (tab !== 'states') {
					loads.states.start()
					stateResources = undefined
				}
				if (tab !== 'theme') {
					loads.theme.start()
					themeResources = undefined
				}
				loadResourceTypes()
			})
		}
	})

	// Deep link: #/resource/<path> opens that resource's edit drawer, #/resource_type/<name>
	// that type's viewer. Reactive rather than onMount so a hash change on the already-mounted
	// page (e.g. the AI session preview re-pointing its tab) opens the drawer too. Row links
	// pre-set handledHash: their onclick already opens the drawer.
	const RESOURCE_TYPE_HASH = '#/resource_type/'
	let handledHash = ''
	$effect(() => {
		// A host opens rows itself, and the document's hash is not this page's.
		if (hosted) return
		const hash = page.url.hash
		if (hash.startsWith(RESOURCE_TYPE_HASH)) {
			if (hash === handledHash || !resourceTypes) return
			handledHash = hash
			openResourceTypeViewer(hash.slice(RESOURCE_TYPE_HASH.length))
			return
		}
		if (!hash.startsWith('#/resource/')) {
			// Navigating away from a drawer target must clear the tracker, or
			// re-targeting the same item later would be skipped as already handled.
			handledHash = ''
			return
		}
		if (hash === handledHash || !resourceEditor) return
		// The type decides which editor opens, so wait for the list that carries it.
		if (!resources) return
		handledHash = hash
		const path = hash.slice(11)
		void openResourceFromHash(path)
	})

	/** The listing is narrowed by the active filters, so a deep-linked resource may not be in it.
	 *  Treating that absence as "unknown type" would open the generic form, which materializes a
	 *  default into every field the value omits and so writes a draft just by rendering. Ask the
	 *  server instead. */
	async function openResourceFromHash(path: string) {
		let resourceType = resources?.find((r) => r.path === path)?.resource_type
		if (resourceType === undefined) {
			// The hash can move on while this is in flight, and two lookups can land out of order.
			// Whichever resolves last must not open an editor the URL has already left.
			const openingFor = handledHash
			try {
				resourceType = (
					await ResourceService.getResource({ workspace: $operatingWorkspace!, path })
				).resource_type
			} catch (err) {
				if (handledHash !== openingFor) return
				// Opening the generic form on an unknown type is the very thing this avoids, so a
				// failed lookup opens nothing at all. The hash stays claimed: the effect above reads
				// it, so releasing it here would re-enter this lookup and toast on a loop. Clicking
				// the row is the way to try again.
				sendUserToast(`Could not open ${path}: ${err}`, true)
				return
			}
			if (handledHash !== openingFor) return
		}
		openResourceEditor(path, resourceType)
	}

	let showTable = $derived(tab != 'types')

	let activeFilters = $derived(hasActiveFilters(filters.val))

	const emptyStates: Record<string, { icon: any; title: string; description: string }> = {
		workspace: {
			icon: Boxes,
			title: 'No resources yet',
			description:
				'Resources hold the connection settings and credentials your scripts, flows and apps use to reach external systems.'
		},
		mcp: {
			icon: Plug,
			title: 'No MCP servers yet',
			description:
				'An MCP server gives AI agents its tools. Connect one here, then add it to an agent as a tool.'
		},
		states: {
			icon: Database,
			title: 'No states yet',
			description:
				'States appear here once a script stores data to keep it persistent between runs of the same trigger.'
		},
		cache: {
			icon: Zap,
			title: 'No cached results yet',
			description:
				'Cached results appear here once a flow step with caching enabled has run at least once.'
		},
		theme: {
			icon: Palette,
			title: 'No themes yet',
			description:
				'Themes are CSS for the legacy low-code app editor only. Add one from the CSS panel of an app — they cannot be created here.'
		}
	}
	let emptyState = $derived(emptyStates[tab] ?? emptyStates.workspace)
</script>

<ConfirmationModal
	open={Boolean(deleteConfirmedCallback)}
	title="Remove resource"
	confirmationText="Remove"
	trashbin
	on:canceled={() => {
		deleteConfirmedCallback = undefined
	}}
	on:confirmed={() => {
		if (deleteConfirmedCallback) {
			deleteConfirmedCallback()
		}
		deleteConfirmedCallback = undefined
	}}
>
	<div class="flex flex-col w-full space-y-4">
		<span
			>Are you sure you want to remove <span class="font-semibold break-all">{deletePath}</span
			>?</span
		>
		{#if deleteIsLinked}
			<Alert type="warning" title="Linked variable">
				This resource is linked with a variable of the same path. That variable is deleted with it,
				unless another resource still references it.
			</Alert>
		{/if}
		<Alert type="info" title="Bypass confirmation">
			<div>
				You can press
				<Badge color="dark-gray">SHIFT</Badge>
				while removing a resource to bypass confirmation.
			</div>
		</Alert>
	</div>
</ConfirmationModal>

<ConfirmationModal
	open={Boolean(reconnectConfirm)}
	title="Reconnect resource"
	confirmationText="Reconnect"
	type="reload"
	on:canceled={() => {
		reconnectConfirm = undefined
	}}
	on:confirmed={() => {
		reconnectConfirm?.reconnect()
		reconnectConfirm = undefined
	}}
>
	<span>
		Once reconnected, every script, flow and trigger using
		<span class="font-semibold break-all">{reconnectConfirm?.path}</span> acts as the account you sign
		in with.
	</span>
</ConfirmationModal>

<DeployWorkspaceDrawer bind:this={deploymentDrawer} />

<Drawer bind:this={inferrer} size="800px">
	<DrawerContent title="Infer type from JSON" on:close={() => inferrer?.toggleDrawer?.()}>
		{#await import('$lib/components/SimpleEditor.svelte') then SimpleEditor}
			<SimpleEditor.default
				bind:code={inferrerJson}
				lang="json"
				class="h-full"
				fixedOverflowWidgets={false}
			/>
		{/await}
		{#snippet actions()}
			<Button unifiedSize="sm" on:click={inferJson}>Infer</Button>
		{/snippet}
	</DrawerContent>
</Drawer>

<Drawer
	bind:this={resourceTypeViewer}
	size="800px"
	on:close={() => {
		if (window.location.hash.startsWith(RESOURCE_TYPE_HASH)) clearPageDrawerAnchor(RESOURCES_PATH)
	}}
>
	<DrawerContent title={resourceTypeViewerObj.rt} on:close={resourceTypeViewer.closeDrawer}>
		{#snippet titleExtra()}
			<IconedResourceType
				name={resourceTypeViewerObj.rt}
				formatExtension={resourceTypeViewerObj.formatExtension}
				isFileset={resourceTypeViewerObj.isFileset}
				silent
				width="20px"
				height="20px"
			/>
		{/snippet}
		<div class="flex flex-col gap-6">
			{#if resourceTypeViewerObj.description}
				<GfmMarkdown md={resourceTypeViewerObj.description ?? ''} prose="sm" noPadding />
			{/if}
			{#if resourceTypeViewerObj.isFileset}
				<Alert type="info" title="Fileset resource type">
					This resource type represents a collection of files. Each file is identified by its
					relative path and contains text content. In the CLI, filesets are stored as directories.
				</Alert>
			{:else if resourceTypeViewerObj.formatExtension}
				<Alert
					type="info"
					title="Plain text file resource (.{resourceTypeViewerObj.formatExtension})"
				>
					This resource type represents a plain text file with a <b
						>.{resourceTypeViewerObj.formatExtension}</b
					>
					extension. (e.g. <b>my_file.{resourceTypeViewerObj.formatExtension}</b>)
				</Alert>
			{:else}
				<SchemaViewer schema={resourceTypeViewerObj.schema} />
			{/if}
		</div>
	</DrawerContent>
</Drawer>

<Drawer bind:this={editResourceTypeDrawer} size="800px">
	<DrawerContent title="Edit resource type" on:close={editResourceTypeDrawer.closeDrawer}>
		{#snippet actions()}
			<Button
				startIcon={{ icon: Save }}
				on:click={updateResourceType}
				unifiedSize="md"
				variant="accent">Update</Button
			>
		{/snippet}
		<div class="flex flex-col gap-6">
			<label for="inp">
				<div class="mb-1 font-semibold text-emphasis text-xs gap-1 flex flex-row items-center"
					>Name
					<div class="flex flex-row items-center gap-x-4">
						<div class="flex flex-row items-center">
							<div class="inline-block">
								<input
									disabled
									id="inp"
									type="text"
									bind:value={editResourceType.name}
									class={classNames('!h-8  !border !border-gray-200')}
								/>
							</div>
						</div>
					</div>
				</div></label
			>
			<label>
				<div class="mb-1 font-semibold text-emphasis text-xs">Description</div>
				<textarea use:autosize autocomplete="off" bind:value={editResourceType.description}
				></textarea></label
			>
			<div>
				{#if editResourceType.isFileset}
					<Alert type="info" title="Fileset resource type">
						This resource type represents a collection of files. The schema cannot be edited.
					</Alert>
				{:else if editResourceType.formatExtension}
					<Alert type="info" title="Plain text file resource (.{editResourceType.formatExtension})">
						This resource type represents a plain text file with a <b
							>.{editResourceType.formatExtension}</b
						>
						extension. (e.g. <b>my_file.{editResourceType.formatExtension}</b>). The schema only
						contains a `content` field and thus cannot be edited.
					</Alert>
				{:else}
					<div class="mb-1 font-semibold text-emphasis text-xs">Schema</div>
					{#if editResourceTypeRemovesKeys}
						<Alert
							type="warning"
							size="xs"
							class="mb-2"
							title="Existing resources keep removed properties and still pass them to scripts"
						/>
					{/if}
					<div class="flex flex-col gap-2">
						<!-- Dynamic, like the one below: the schema editor reaches monaco. -->
						{#await import('$lib/components/schema/EditableSchemaWrapper.svelte') then EditableSchemaWrapper}
							<EditableSchemaWrapper.default bind:schema={editResourceType.schema} noPreview />
						{/await}
					</div>
				{/if}
			</div>
		</div>
	</DrawerContent>
</Drawer>

<Drawer bind:this={resourceTypeDrawer} size="1200px">
	<DrawerContent title="Create resource type" on:close={resourceTypeDrawer.closeDrawer}>
		{#snippet actions()}
			<Button
				unifiedSize="md"
				variant="accent"
				startIcon={{ icon: Save }}
				on:click={addResourceType}
				disabled={!isNewResourceTypeNameValid || resourceTypeNameExists}>Save</Button
			>
		{/snippet}
		<div class="flex flex-col gap-6">
			<label for="inp">
				<div class="mb-1 font-semibold text-emphasis text-xs gap-1 flex flex-row items-center"
					>Name<Required required={true} /><Tooltip>
						Resource types are synchronized with the official types on the hub regularly. The `c_`
						prefix is to avoid name clashes with them.
					</Tooltip></div
				>
				<div class="flex flex-row items-center gap-x-4">
					<div class="flex flex-row items-center">
						{#if !disableCustomPrefix}
							<span
								class="border border-r-0 rounded-l py-1 text-sm bg-surface-secondary inline-block w-8 h-8 px-2"
							>
								c_
							</span>
						{/if}

						<div class="inline-block">
							<input
								id="inp"
								type="text"
								bind:value={newResourceType.name}
								class={classNames('!h-8  !border ', !disableCustomPrefix ? '!rounded-l-none' : '')}
								oninput={validateResourceTypeName}
							/>
						</div>
					</div>
					{#if operatingUser.current?.is_admin || operatingUser.current?.is_super_admin}
						<Toggle
							bind:checked={disableCustomPrefix}
							options={{ right: 'disable c_ prefix (admin only)' }}
						/>
					{/if}
				</div>
				{#if newResourceType.name}
					{#if !isNewResourceTypeNameValid}
						<p class="mt-1 px-2 text-red-600 dark:text-red-400 text-2xs"
							>Name must be snake_case!
							<button onclick={toSnakeCase} class="text-blue-600">Fix...</button></p
						>
					{:else if resourceTypeNameExists}
						<p class="mt-1 px-2 text-red-600 dark:text-red-400 text-2xs"
							>A resource type with this name already exists!</p
						>
					{/if}
				{/if}
			</label>
			<label>
				<div class="mb-1 font-semibold text-emphasis text-xs">Description</div>
				<textarea use:autosize autocomplete="off" bind:value={newResourceType.description}
				></textarea></label
			>
			<div>
				<div class="flex justify-between w-full items-center mb-1">
					<div class="font-semibold text-emphasis text-xs">Schema</div>
					<div class="w-full flex flex-row-reverse">
						<Button
							on:click={openInferrer}
							unifiedSize="md"
							variant="default"
							startIcon={{ icon: Braces }}
						>
							Infer schema from a json value
						</Button>
					</div>
				</div>

				<div class="flex flex-col gap-2">
					{#await import('$lib/components/schema/EditableSchemaWrapper.svelte') then EditableSchemaWrapper}
						<EditableSchemaWrapper.default
							bind:schema={newResourceType.schema}
							bind:formatExtension={newResourceType.formatExtension}
							bind:isFileset={newResourceType.isFileset}
							fullHeight
						/>
					{/await}
				</div>
			</div>
		</div>
	</DrawerContent>
</Drawer>

{#if $operatingWorkspace && !editRights.capabilities.visibility.resources}
	<div class="bg-red-100 border-l-4 border-red-600 text-orange-700 p-4 m-4 mt-12" role="alert">
		<p class="font-bold">Unauthorized</p>
		<p>Page not available for your role</p>
	</div>
{:else}
	<CenteredPage>
		<PageHeader
			title="Resources"
			tooltip="Save and permission rich objects (JSON) including credentials obtained through OAuth."
			documentationLink="https://www.windmill.dev/docs/core_concepts/resources_and_types"
		>
			{#if showCreateButtons}
				<div class="flex flex-row justify-end gap-4">
					<Button
						variant="default"
						unifiedSize="md"
						startIcon={{ icon: Plus }}
						on:click={startNewType}
						aiId="resources-add-resource-type"
						aiDescription="Add resource type"
					>
						Add resource type
					</Button>
					<Button
						variant="default"
						unifiedSize="md"
						startIcon={{ icon: Plug }}
						on:click={() => mcpConnectDrawer?.openDrawer()}
						aiId="resources-connect-mcp"
						aiDescription="Connect MCP server"
					>
						Connect MCP server
					</Button>
					<Button
						unifiedSize="md"
						variant="accent"
						startIcon={{ icon: Boxes }}
						on:click={() => appConnect?.open?.()}
						aiId="resources-add-resource"
						aiDescription="Add resource"
					>
						Add resource
					</Button>
				</div>
			{/if}
		</PageHeader>
		<NoDirectDeployAlert onUpdateCanEditStatus={(v) => (showCreateButtons = v)} />
		<div class="flex justify-between">
			<Tabs class="w-full" bind:selected={tab} on:selected={(e) => selectTab(e.detail as typeof tab)}>
				<Tab value="workspace" label="Workspace" icon={Building} />
				<Tab value="mcp" label="MCP servers" icon={Plug} />
				<Tab value="types" label="Resource Types">
					{#snippet extra()}
						<Tooltip
							documentationLink="https://www.windmill.dev/docs/core_concepts/resources_and_types"
						>
							Every resource has a Resource Type attached to it which contains its schema and make
							it easy in scripts and flows to accept only resources of a specific resource type.
						</Tooltip>
					{/snippet}
				</Tab>
				{#if moreTab}
					<Tab value={moreTab.value} label={moreTab.label}>
						{#snippet extra()}
							<Tooltip>{moreTab.tooltip}</Tooltip>
						{/snippet}
					</Tab>
				{/if}
				<div class="flex items-center px-1">
					<Dropdown
						size="xs"
						placement="bottom-start"
						triggerLabel="More tabs"
						items={MORE_TABS.filter((t) => t.value !== tab).map((t) => ({
							displayName: t.label,
							action: () => selectTab(t.value)
						}))}
					/>
				</div>
			</Tabs>
			<div class="flex gap-2 grow justify-end">
				<Button
					unifiedSize="md"
					iconOnly
					onClick={reload}
					startIcon={{
						icon: RotateCw,
						classes: loading[tab] || loading.types ? 'animate-spin' : ''
					}}
				/>
				{#if tab == 'types'}
					<FilterSearchbar
						schema={resourceTypesFilterSchema}
						class="max-w-[26rem] grow"
						bind:value={resourceTypesFilters.val}
						placeholder="Filter resource types..."
					/>
				{:else}
					<FilterSearchbar
						schema={resourcesFilterSchema}
						class="max-w-[26rem] grow"
						bind:value={filters.val}
						placeholder="Filter resources..."
						presets={folderPresets}
					/>
				{/if}
			</div>
		</div>
		<TabFade key={tab}>
			{#if showTable}
				<div class="overflow-x-auto pb-40 mt-4">
					{#if loading[tab]}
						<Skeleton layout={[0.5, [2], 1]} />
						{#each new Array(6) as _}
							<Skeleton layout={[[4], 0.7]} />
						{/each}
					{:else if filteredItems?.length == 0}
						{#if activeFilters}
							<EmptyState
								icon={SearchX}
								title="No resources found"
								description="No resource matches the current filters. Try clearing or widening them."
							/>
						{:else}
							<EmptyState
								icon={emptyState.icon}
								title={emptyState.title}
								description={emptyState.description}
								action={tab == 'workspace' && showCreateButtons
									? {
											label: 'Add a resource',
											icon: Boxes,
											onClick: () => appConnect?.open?.(),
											aiId: 'resources-empty-add-resource',
											aiDescription: 'Add resource'
										}
									: tab == 'mcp' && showCreateButtons
										? {
												label: 'Connect an MCP server',
												icon: Plug,
												onClick: () => mcpConnectDrawer?.openDrawer(),
												aiId: 'resources-empty-connect-mcp',
												aiDescription: 'Connect MCP server'
											}
										: undefined}
							/>
						{/if}
					{:else}
						<DataTable>
							<Head>
								<Row>
									<Cell head first />
									<Cell head>Path</Cell>
									<Cell head>Resource type</Cell>
									<Cell head>Description</Cell>
									<Cell head>Status</Cell>
									<Cell head last actions>Actions</Cell>
								</Row>
							</Head>
							<tbody class="divide-y bg-surface">
								{#if filteredItems}
									{#each filteredItems as { path, description, resource_type, extra_perms, workspace_id, is_oauth, is_linked, account, refresh_error, is_expired, grant_type, scopes, client, is_workspace_integration, marked, is_refreshed, labels, inherited_labels, ws_specific, draft_only, is_draft }}
										{@const hasDraft =
											getLocalDraftHint($operatingWorkspace, 'resource', path) ?? is_draft}
										{@const canWrite =
											editRights.canEditItem('resource', path, extra_perms) &&
											workspace_id == $operatingWorkspace}
										<Row>
											<Cell first>
												<SharedBadge {canWrite} extraPerms={extra_perms} />
											</Cell>
											<Cell>
												<div class="flex items-center gap-2">
													<a
														class="break-all"
														href="#/resource/{path}"
														onclick={(e) => {
															if (!hosted && isNewTabClick(e)) return
															handledHash = `#/resource/${path}`
															openResourceEditor(path, resource_type)
														}}
														>{#if marked}{@html marked}{:else}{path}{/if}{hasDraft ? '*' : ''}</a
													>
													<DraftBadge {draft_only} is_draft={hasDraft} />
													{#if labels?.length}
														<div class="flex items-center gap-0.5">
															{#each labels as label}
																<Badge
																	color="blue"
																	small
																	class="px-1"
																	title="Label: {label}"
																	clickable
																	onclick={() => {
																		const arr = (filters.val.label ?? '').split(',').filter(Boolean)
																		const idx = arr.indexOf(label)
																		if (idx >= 0) arr.splice(idx, 1)
																		else arr.push(label)
																		const newFilters = { ...filters.val }
																		if (arr.length) newFilters.label = arr.join(',')
																		else delete newFilters.label
																		filters.val = newFilters
																	}}>{label}</Badge
																>
															{/each}
														</div>
													{/if}
													<InheritedLabels labels={inherited_labels} />
												</div>
											</Cell>
											<Cell>
												<a
													href="{RESOURCE_TYPE_HASH}{resource_type}"
													onclick={(e) => {
														if (!hosted && isNewTabClick(e)) return
														handledHash = `${RESOURCE_TYPE_HASH}${resource_type}`
														openResourceTypeViewer(resource_type)
													}}
												>
													<IconedResourceType
														name={resource_type}
														after={true}
														formatExtension={resourceNameToFileExt(resource_type)}
														isFileset={resourceNameIsFileset(resource_type)}
													/>
												</a>
											</Cell>
											<Cell>
												<div class="flex items-center min-h-8 w-full min-w-0 max-w-[30rem]">
													<span
														class="text-primary text-xs whitespace-pre-wrap ellipsize-multi-line [-webkit-line-clamp:2]"
														title={removeMarkdown(description ?? '')}
													>
														{removeMarkdown(truncate(description ?? '', 200))}
													</span>
												</div>
											</Cell>
											<Cell>
												<div class="flex flex-row text-center">
													<div class="w-10">
														{#if is_linked}
															<Popover>
																<Link size={16} />
																{#snippet text()}
																	<div>
																		This resource is linked with a variable of the same path. They
																		are deleted and renamed together.
																	</div>
																{/snippet}
															</Popover>
														{/if}
													</div>
													<div class="w-10">
														{#if is_refreshed}
															<Popover>
																<RotateCw />
																{#snippet text()}
																	<div>
																		The OAuth token will be kept up-to-date in the background by
																		Windmill using its refresh token
																	</div>
																{/snippet}
															</Popover>
														{/if}
													</div>

													{#if is_oauth}
														<div class="w-10 pt-1.5">
															{#if refresh_error}
																<Popover>
																	<Circle
																		class="text-red-600 animate-[pulse_5s_linear_infinite] fill-current"
																		size={12}
																	/>
																	{#snippet text()}
																		<div>
																			Latest exchange of the refresh token did not succeed. Error: {refresh_error}
																		</div>
																		{@render oauthIdentity(
																			resource_type,
																			grant_type,
																			is_workspace_integration
																		)}
																		{@render oauthScopes(resource_type, scopes)}
																	{/snippet}
																</Popover>
															{:else if is_expired}
																<Popover>
																	<Circle
																		class="text-yellow-600 animate-[pulse_5s_linear_infinite] fill-current"
																		size={12}
																	/>

																	{#snippet text()}
																		<div>
																			The access_token is expired, it will get renewed the next time
																			this variable is fetched or you can request is to be refreshed
																			in the dropdown on the right.
																		</div>
																		{@render oauthIdentity(
																			resource_type,
																			grant_type,
																			is_workspace_integration
																		)}
																		{@render oauthScopes(resource_type, scopes)}
																	{/snippet}
																</Popover>
															{:else}
																<Popover>
																	<Circle
																		class="text-green-600 animate-[pulse_5s_linear_infinite] fill-current"
																		size={12}
																	/>
																	{#snippet text()}
																		<div>
																			The resource was connected through OAuth and the token is not
																			expired.
																		</div>
																		{@render oauthIdentity(
																			resource_type,
																			grant_type,
																			is_workspace_integration
																		)}
																		{@render oauthScopes(resource_type, scopes)}
																	{/snippet}
																</Popover>
															{/if}
														</div>
													{/if}
												</div>
											</Cell>
											<Cell last actions>
												<div class="flex justify-end items-center gap-2">
													{#if path && assetCanBeExplored({ kind: 'resource', path }, { resource_type }) && editRights.capabilities.code}
														<ExploreAssetButton
															asset={{ kind: 'resource', path }}
															_resourceMetadata={{ resource_type }}
															class="w-24"
														/>
													{/if}
													<Dropdown
														class="w-fit"
														items={[
															{
																displayName: 'Share',
																icon: UserPlus,
																action: () => {
																	shareModal?.openDrawer?.(path, 'resource')
																}
															},
															{
																displayName: 'Edit',
																icon: Pen,
																disabled: !canWrite || !showCreateButtons,
																action: () => {
																	openResourceEditor(path, resource_type)
																}
															},
															// The agent form covers an agent's configuration, not everything a
															// resource carries: the workspace-specific toggle in particular is
															// only in the generic editor. JSON rather than that editor's form,
															// which would render the configuration field by field and write a
															// default into every one the agent leaves unset. Both write the same
															// draft row, so this is a second view of the same edits.
															...(resource_type === 'ai_agent'
																? [
																		{
																			displayName: 'Edit as JSON',
																			icon: Braces,
																			disabled: !canWrite || !showCreateButtons,
																			action: () => {
																				// The drawer anchors itself in the hash, which the deep-link
																				// effect would then read and route back to the agent editor.
																				// Claim it first, as the row's own link does.
																				handledHash = `#/resource/${path}`
																				// A host's item tab opens an agent on JSON already.
																				if (hosted) hosted.openItem(path)
																				else resourceEditor?.initEdit?.(path, { json: true })
																			}
																		}
																	]
																: []),
															...(!ws_specific && isDeployable('resource', path, deployUiSettings)
																? [
																		{
																			displayName: 'Deploy to prod/staging',
																			icon: FileUp,
																			action: () => {
																				deploymentDrawer?.openDrawer(path, 'resource')
																			}
																		}
																	]
																: []),
															{
																displayName: 'Delete',
																disabled: !canWrite || !showCreateButtons,
																icon: Trash,
																type: 'delete',
																action: (event) => {
																	// TODO
																	// @ts-ignore
																	if (event?.shiftKey) {
																		deleteResource(path, account)
																	} else {
																		deleteIsLinked = is_linked ?? false
																		deletePath = path
																		deleteConfirmedCallback = () => {
																			deleteResource(path, account)
																		}
																	}
																}
															},
															...(is_oauth
																? [
																		{
																			displayName: 'Reconnect',
																			icon: Plug,
																			disabled: !canWrite || !showCreateButtons,
																			// A workspace app's account names its service, not a client.
																			action: () => {
																				const reconnect = () =>
																					appConnect?.open?.(
																						client?.endsWith('_sandbox') ? client : resource_type,
																						path,
																						scopes ?? [],
																						is_workspace_integration ?? false
																					)
																				// Everyone using a shared resource acts as whoever reconnects it.
																				if (
																					path.startsWith('f/') ||
																					Object.keys(extra_perms ?? {}).length > 0
																				) {
																					reconnectConfirm = { path, reconnect }
																				} else {
																					reconnect()
																				}
																			}
																		}
																	]
																: []),
															...(account != undefined
																? [
																		{
																			displayName: 'Refresh token',
																			icon: RotateCw,
																			action: async () => {
																				await OauthService.refreshToken({
																					workspace: $operatingWorkspace ?? '',
																					id: account ?? 0,
																					requestBody: {
																						path
																					}
																				})
																				sendUserToast('Token refreshed')
																				loadResources()
																			}
																		}
																	]
																: [])
														]}
													/>
												</div></Cell
											>
										</Row>
									{/each}
								{/if}
							</tbody>
						</DataTable>
					{/if}
				</div>
			{:else if tab == 'types'}
				{#if loading.types}
					<Skeleton layout={[0.5, [2], 1]} />
					{#each new Array(6) as _}
						<Skeleton layout={[[4], 0.7]} />
					{/each}
				{:else if filteredResourceTypes?.length == 0}
					<div class="mt-4">
						<EmptyState
							icon={SearchX}
							title="No resource types found"
							description="No resource type matches the current filters. Try clearing or widening them."
						/>
					</div>
				{:else}
					<div class="overflow-auto mt-4">
						<DataTable>
							<Head>
								<Row>
									<Cell head first>Name</Cell>
									<Cell head>Description</Cell>
									<Cell head>Resources</Cell>
									<Cell head last actions>Actions</Cell>
								</Row>
							</Head>
							<tbody class="divide-y bg-surface">
								{#if filteredResourceTypes}
									{#each filteredResourceTypes as { name, description, workspace_id, format_extension, is_fileset }}
										{@const canWrite = workspace_id == $operatingWorkspace}
										<Row>
											<Cell first>
												<a
													href="{RESOURCE_TYPE_HASH}{name}"
													onclick={(e) => {
														if (!hosted && isNewTabClick(e)) return
														handledHash = `${RESOURCE_TYPE_HASH}${name}`
														openResourceTypeViewer(name)
													}}
												>
													<IconedResourceType
														after={true}
														{name}
														formatExtension={format_extension}
														isFileset={is_fileset}
													/>
												</a>
											</Cell>
											<Cell>
												<!-- Fixed at two lines: min-h so short descriptions still set the same row
													height as long ones, line-clamp so long ones cannot push the row taller.
													title carries the whole thing, since the clamp hides the rest. -->
												<div class="flex items-center min-h-8 w-full min-w-0 max-w-[30rem]">
													<span
														class="text-primary text-xs whitespace-pre-wrap ellipsize-multi-line [-webkit-line-clamp:2]"
														title={removeMarkdown(description ?? '')}
													>
														{removeMarkdown(truncate(description ?? '', 200))}
													</span>
												</div>
											</Cell>
											<Cell>{resourceCounts ? (resourceCounts[name] ?? 0) : '-'}</Cell>
											<Cell last actions>
												{#if !canWrite}
													<!-- Badge is inline-flex, so it needs a right-aligning wrapper to sit
														flush with the action buttons on the rows that have them. -->
													<div class="flex justify-end">
														<Badge>
															Shared globally
															<Tooltip>
																This resource type is from the 'admins' workspace shared with all
																workspaces
															</Tooltip>
														</Badge>
													</div>
												{:else if operatingUser.current?.is_admin || operatingUser.current?.is_super_admin}
													<div class="flex flex-row-reverse gap-2">
														<Button
															unifiedSize="sm"
															variant="default"
															disabled={!showCreateButtons}
															btnClasses="border-0"
															startIcon={{ icon: Trash }}
															on:click={() => handleDeleteResourceType(name)}
															destructive
														>
															Delete
														</Button>
														<Button
															unifiedSize="sm"
															variant="default"
															disabled={!showCreateButtons}
															startIcon={{ icon: Pen }}
															on:click={() => startEditResourceType(name)}
														>
															Edit
														</Button>
													</div>
												{:else}
													<Badge>
														Non Editable
														<Tooltip>
															Since resource types are shared with the whole workspace, only admins
															can edit/delete them
														</Tooltip>
													</Badge>
												{/if}
											</Cell>
										</Row>
									{/each}
								{/if}
							</tbody>
						</DataTable>
					</div>
				{/if}
				<div class="flex flex-wrap items-center gap-2 mt-4">
					<SyncResourceTypes
						onSynced={async () => {
							$resourceTypesStore = undefined
							await loadResourceTypes()
						}}
					/>
				</div>
			{/if}
		</TabFade>
	</CenteredPage>
{/if}

<SupabaseConnect bind:this={supabaseConnect} on:refresh={loadResourcesAndCounts} />
<AppConnect bind:this={appConnect} on:refresh={loadResourcesAndCounts} />

<Drawer bind:this={mcpConnectDrawer} size="600px">
	<DrawerContent title="MCP server" on:close={() => mcpConnectDrawer?.closeDrawer()}>
		{#if $operatingWorkspace}
			<McpConnect
				workspace={$operatingWorkspace}
				bordered={false}
				onConnected={() => {
					logFeatureUsage('mcp', 'resources_connect')
					mcpConnectDrawer?.closeDrawer()
					tab = 'mcp'
					loading.mcp = true
					loadMcp()
					loadResourcesAndCounts()
				}}
			/>
		{/if}
	</DrawerContent>
</Drawer>

<ResourceEditorDrawer
	bind:this={resourceEditor}
	workspace={$operatingWorkspace}
	on:refresh={loadResourcesAndCounts}
	onRestored={loadResourcesAndCounts}
/>

<ShareModal
	bind:this={shareModal}
	on:change={() => {
		loadResources()
	}}
/>

<!-- Same capabilities as from a flow step: the editor is the same one, so which surface opened it
     must not decide whether its tools can be written with the copilot. -->
<!-- Imported only once an agent is opened: the editor pulls in the flow editor, which is most of
     this route's JavaScript and none of what the resources table needs. -->
{#if !hosted && agentEditorTarget()}
	{#await import('$lib/components/flows/content/AgentEditorModal.svelte') then { default: AgentEditorModal }}
		<AgentEditorModal
			enableAi={$copilotInfo.enabled}
			owns={(t) => t.host === undefined}
			onRenamed={(from, to) => {
				void loadResources()
				// Only while the dialog still shows the agent: closed mid-request, it already cleared the
				// anchor, and writing it back would reopen the editor on refresh.
				if (agentEditorTarget()?.path !== from) return
				// Claimed first, as a row click does, so the deep-link effect does not reopen it.
				handledHash = `#/resource/${to}`
				setPageDrawerAnchor(RESOURCES_PATH, to)
			}}
		/>
	{/await}
{/if}

<!-- Slack's bot and user tokens both come from the sign-in flow, so its grant does not
     say whose identity the token carries. -->
{#snippet oauthIdentity(
	resourceType: string,
	grantType: string | undefined,
	viaWorkspaceApp: boolean | undefined
)}
	{#if grantType === 'client_credentials'}
		<div class="mt-2">Connected as an app, with client credentials.</div>
	{:else if !(oauthConnectRegistry as Record<string, any>)[resourceType]?.user_scopes}
		<div class="mt-2">Connected as the user who connected it, with authorization code.</div>
	{/if}
	{@const service = viaWorkspaceApp ? serviceForResourceType(resourceType) : undefined}
	{#if service}
		<div class="mt-2">
			Connected through the workspace's own {NATIVE_TRIGGER_SERVICES[service].serviceDisplayName} app
			(Workspace settings → Integration triggers).
		</div>
	{:else if grantType !== 'client_credentials'}
		<div class="mt-2">Connected through the instance's OAuth client.</div>
	{/if}
{/snippet}

{#snippet oauthScopes(resourceType: string, scopes: string[] | undefined)}
	{#if resourceType === 'nextcloud'}
		<div class="mt-2">Scopes: full access</div>
	{:else if scopes?.length}
		<div class="mt-2 flex flex-col gap-0.5">
			<span>Scopes:</span>
			{#each scopes as scope (scope)}
				<code class="text-2xs break-all">{scope}</code>
			{/each}
		</div>
	{/if}
{/snippet}
