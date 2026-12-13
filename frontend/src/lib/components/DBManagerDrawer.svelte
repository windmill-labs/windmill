<script lang="ts">
	import { enterpriseLicense, superadmin, userStore, workspaceStore } from '$lib/stores'
	import { WorkspaceService, type DataTableTables } from '$lib/gen'
	import { listUsableDatatableRoles } from './datatableUsableRoles'
	import Button from './common/button/Button.svelte'
	import Drawer from './common/drawer/Drawer.svelte'
	import DrawerContent from './common/drawer/DrawerContent.svelte'
	import Select from './select/Select.svelte'
	import {
		ArrowLeft,
		Code,
		Copy,
		Download,
		Network,
		Plus,
		RefreshCcw,
		Table2,
		Tag,
		Upload,
		X
	} from 'lucide-svelte'
	import DBManagerContent from './DBManagerContent.svelte'
	import DropdownV2 from './DropdownV2.svelte'
	import { flip } from 'svelte/animate'
	import type { PendingRowAction } from './DBManager.svelte'
	import type { DbManagerTab, DbManagerTabKind } from './dbManagerTabs.svelte'
	import { logFeatureUsage } from '$lib/utils/featureUsage'
	import { getDbType } from './dbOps'
	import { renderDbQuotedIdentifier } from './apps/components/display/dbtable/utils'
	import DataTableMigrationsButton from './workspaceSettings/DataTableMigrationsButton.svelte'
	import DataTablePermissionsButton from './workspaceSettings/DataTablePermissionsButton.svelte'
	import { resource } from 'runed'
	import { tick, untrack } from 'svelte'
	import type { DbManagerUriState } from './dbManagerDrawerModel.svelte'
	import {
		ADMIN_DATATABLE_ROLE,
		datatableNameTakesRole,
		defaultMigrationRole,
		type DatatableRowAction
	} from './dbTypes'
	import ResourcePicker from './ResourcePicker.svelte'
	import Alert from './common/alert/Alert.svelte'
	import { sendUserToast } from '$lib/toast'
	import { isCloudHosted } from '$lib/cloud'
	import { useDbManagerTag } from './dbManagerTag.svelte'
	import DbWorkerTagButton from './DbWorkerTagButton.svelte'

	interface Props {
		uriState: DbManagerUriState
		/** Z-index offset for the drawer, useful when opening from within modals */
		offset?: number
	}

	let { uriState, offset = 0 }: Props = $props()

	function connectTargetLabel(input: NonNullable<DbManagerUriState['input']>): string {
		if (input.type === 'ducklake') return `ducklake ${input.ducklake}`
		return input.resourcePath.startsWith('datatable://')
			? `data table ${input.resourcePath.slice('datatable://'.length)}`
			: `${input.resourceType} resource ${input.resourcePath}`
	}

	let open = $derived(uriState.open)

	// The workspace the drawer's DB operations run against — the acting workspace of
	// the editor that opened it (set via openDrawer), else the nav workspace.
	let ws = $derived(uriState.workspace ?? $workspaceStore)

	// A create started on a data table other than the current one: survives the
	// re-mount the switch causes.
	let pendingAction = $state<PendingRowAction | undefined>(undefined)

	// Read once through primitives: the getters return values of a freshly parsed URL, which
	// changes on every table click, and the listings below must not refetch for that.
	const selectedDatatable = $derived(uriState.selectedDatatable)
	const selectedRole = $derived(uriState.selectedRole)

	// Roles the caller may use, to settle the role before anything connects. Offering only
	// these is a convenience: the server refuses any other.
	const usableRoles = resource(
		() => [ws, selectedDatatable, uriState.connectConfirmed] as const,
		async ([workspace, datatable, confirmed]) => {
			if (!workspace || !datatable || !confirmed) return undefined
			try {
				return {
					workspace,
					datatable,
					...(await listUsableDatatableRoles(workspace, datatable))
				}
			} catch (e) {
				// Never leave the drawer waiting on this: fall back to the
				// unpermissioned shape so it opens and the server picks the role.
				console.error('Failed to load datatable roles:', e)
				return {
					workspace,
					datatable,
					permissioned: false,
					roles: [],
					default_role: ADMIN_DATATABLE_ROLE
				}
			}
		}
	)

	// A resource keeps its previous value while refetching, and roles are per data table of one
	// workspace: settling from another answer would connect to this data table as a role it may
	// not even have.
	const rolesOfCurrent = $derived(
		usableRoles.current?.datatable === selectedDatatable && usableRoles.current?.workspace === ws
			? usableRoles.current
			: undefined
	)

	// Nothing that connects runs until the role is settled: a first round sent without a role
	// would run — and cache — as whatever the server defaults to.
	const roleSettled = $derived(
		!uriState.isDatatableInput ||
			(rolesOfCurrent !== undefined &&
				(!rolesOfCurrent.permissioned ||
					rolesOfCurrent.roles.length === 0 ||
					selectedRole !== undefined ||
					// Its reference cannot name a role, so it connects as the default one.
					(selectedDatatable !== undefined && !datatableNameTakesRole(selectedDatatable))))
	)

	// Make the role explicit before anything queries the data table, so the URL, the
	// cache and every migration the manager writes name it. A role already in the URL
	// is kept even when it is not usable: the server refuses it, visibly.
	$effect(() => {
		const roles = rolesOfCurrent
		if (
			!roles?.permissioned ||
			selectedRole !== undefined ||
			(selectedDatatable !== undefined && !datatableNameTakesRole(selectedDatatable))
		)
			return
		const effective = roles.roles.includes(roles.default_role) ? roles.default_role : roles.roles[0]
		if (effective) untrack(() => (uriState.selectedRole = effective))
	})

	const contentInput = $derived.by(() => {
		const input = uriState.effectiveInput
		if (input?.type !== 'database' || selectedDatatable === undefined) return input
		const migrationRole = defaultMigrationRole(
			selectedDatatable,
			rolesOfCurrent?.permissioned,
			rolesOfCurrent?.default_role
		)
		return migrationRole === undefined ? input : { ...input, migrationRole }
	})

	// Every data table with its schemas and tables, in one call: this is what the
	// left pane's tree navigates, so it has to cover the data tables the user is
	// not currently on, not just the selected one. The privileges it reports are
	// the connected role's, so the role picked on the open data table is part of
	// what is being asked. Gated on the drawer being open on a data table: this
	// reaches every data table's database in turn, and the component is mounted on
	// every logged-in page.
	let datatablesRun = 0
	const datatables = resource(
		() =>
			[
				open && uriState.isDatatableInput && uriState.connectConfirmed,
				ws,
				selectedDatatable,
				selectedRole,
				roleSettled
			] as const,
		async ([active, workspace, roleFor, role, settled]): Promise<DataTableTables[]> => {
			if (!active || !workspace) return []
			if (!settled) return untrack(() => datatables.current)
			const run = ++datatablesRun
			try {
				const result = await WorkspaceService.listDataTableTables({ workspace, roleFor, role })
				// An answer for a selection that has since changed describes another role.
				return run === datatablesRun ? result : untrack(() => datatables.current)
			} catch (e) {
				console.error('Failed to load datatables:', e)
				return run === datatablesRun ? [] : untrack(() => datatables.current)
			}
		},
		{ initialValue: [] }
	)

	function handleClose() {
		uriState.closeDrawer()
		dbManagerContent?.clearReplResult()
	}

	$effect(() => {
		if (!open) {
			uriState.closeDrawer()
			// An action asked for on one data table must not be waiting when the
			// drawer is next opened on another database — or on no data table at
			// all, where nothing would recognise it as foreign.
			pendingAction = undefined
		}
	})

	let dbManagerContent: DBManagerContent | undefined = $state()

	// Per-database worker tag override, remembered across drawer opens.
	const workerTag = useDbManagerTag(
		() => ws,
		() => uriState.effectiveInput
	)

	let hasReplResult = $state(false)

	// The tabs start where the right pane does, so a narrow tree pane would run them into the
	// title: below the room the title needs, in pixels, it goes.
	const TITLE_ROOM_PX = 200
	let showTitle = $derived.by(() => {
		const left = dbManagerContent?.dbManager()?.mainPaneLeft()
		return !dbManagerContent?.tabsModel() || !left || left >= TITLE_ROOM_PX
	})

	// Only PostgreSQL has a diagram.
	let diagramSupported = $derived(
		!!uriState.effectiveInput && getDbType(uriState.effectiveInput) === 'postgresql'
	)

	const TAB_KINDS: { kind: DbManagerTabKind; label: string; icon: typeof Table2 }[] = [
		{ kind: 'data', label: 'Data', icon: Table2 },
		{ kind: 'diagram', label: 'Diagram', icon: Network },
		{ kind: 'sql', label: 'SQL Editor', icon: Code }
	]
	/** A plain mouse wheel scrolls vertically, which the tab strip cannot: turn it sideways.
	 * Registered by hand because Svelte's `onwheel` is passive and cannot prevent the default. */
	function wheelScrollsSideways(el: HTMLElement) {
		const onWheel = (e: WheelEvent) => {
			if (e.deltaX || !e.deltaY || el.scrollWidth <= el.clientWidth) return
			el.scrollLeft += e.deltaY
			e.preventDefault()
		}
		el.addEventListener('wheel', onWheel, { passive: false })
		return () => el.removeEventListener('wheel', onWheel)
	}

	function quotedTableName(schema: string | undefined, table: string): string {
		const input = uriState.effectiveInput
		if (!input) return table
		const q = (name: string) => renderDbQuotedIdentifier(name, getDbType(input))
		return schema ? `${q(schema)}.${q(table)}` : q(table)
	}

	let draggedTabId: string | undefined = $state()
	let dropTarget: { id: string; side: 'before' | 'after' } | undefined = $state()
	function tabLabel(tab: DbManagerTab): string {
		if (tab.kind === 'data') return tab.table ?? 'Data'
		return TAB_KINDS.find((k) => k.kind === tab.kind)!.label
	}

	// Export/Import state
	let exportDrawerOpen = $state(false)
	let exportResult = $state('')
	let importDrawerOpen = $state(false)
	let workerTagOpen = $state(false)
	let importLoading = $state(false)
	let importSource = $state<string | undefined>(undefined)
	/** Which database an import writes into; set when driven from a tree row. */
	let importTarget = $state<string | undefined>(undefined)
	let importBehavior = $state<'schema_only' | 'schema_and_data'>('schema_only')

	let isPostgresqlInput = $derived(
		uriState.isDatatableInput ||
			(uriState.input?.type === 'database' && uriState.input.resourceType === 'postgresql')
	)
	let enableImportExport = $derived(isPostgresqlInput)

	function toSourceIdentifier(raw: string): string {
		if (raw.startsWith('datatable://') || raw.startsWith('$res:')) return raw
		return `$res:${raw}`
	}

	function currentSourceIdentifier(): string | undefined {
		const input = uriState.effectiveInput
		if (!input || input.type !== 'database') return undefined
		return toSourceIdentifier(input.resourcePath)
	}

	// The tree's row menus act on the data table of the row that was clicked, which
	// is not necessarily the one currently open — so the target is set first and the
	// headless modals are keyed on it.
	let actionDatatable = $state<string | undefined>(undefined)
	let migrationsModal = $state<DataTableMigrationsButton | undefined>()
	let permissionsDrawer = $state<DataTablePermissionsButton | undefined>()

	async function runDatatableAction(datatable: string, action: DatatableRowAction) {
		actionDatatable = datatable
		// Let the keyed block above mount against the new target before driving it.
		await tick()
		switch (action) {
			case 'migrations':
				migrationsModal?.open()
				break
			case 'roles':
				permissionsDrawer?.open()
				break
			case 'export':
				await handleExportSchema(`datatable://${datatable}`)
				break
			case 'import':
				importTarget = `datatable://${datatable}`
				importDrawerOpen = true
				break
		}
	}

	function refreshManager() {
		dbManagerContent?.refresh()
		dbManagerContent?.dbManager()?.dbTable()?.refresh()
		refreshRoles()
	}

	/** Re-read what the tree and the role picker show: both are answers about the
	 * data table's roles, which the permissions drawer can have just changed. */
	function refreshRoles() {
		datatables.refetch()
		usableRoles.refetch()
		dbManagerContent?.dbManager()?.refreshAcl()
	}

	async function handleExportSchema(explicitSource?: string) {
		const source = explicitSource ?? currentSourceIdentifier()
		if (!source || !ws) return
		try {
			exportResult = await WorkspaceService.exportPgSchema({
				workspace: ws,
				requestBody: { source }
			})
			exportDrawerOpen = true
		} catch (e) {
			sendUserToast(`Failed to export schema: ${e}`, true)
		}
	}

	async function handleImportDatabase() {
		if (!importSource || !ws) return
		const target = importTarget ?? currentSourceIdentifier()
		if (!target) return
		importLoading = true
		try {
			const imported = await WorkspaceService.importPgDatabase({
				workspace: ws,
				requestBody: {
					source: toSourceIdentifier(importSource),
					target,
					fork_behavior: importBehavior
				}
			})
			sendUserToast('Database import completed successfully')
			// The lines after the first name what the import went without.
			for (const warning of imported.split('\n').slice(1)) {
				sendUserToast(warning, 'warning', [], undefined, 20000)
			}
			importDrawerOpen = false
			importSource = undefined
			dbManagerContent?.refresh()
		} catch (e) {
			sendUserToast(`Failed to import database: ${e}`, true)
		} finally {
			importLoading = false
		}
	}
</script>

<Drawer bind:open placement="center" preventEscape {offset} on:close={handleClose}>
	<DrawerContent
		title={showTitle ? (hasReplResult ? 'Query Result' : 'Database Manager') : undefined}
		on:close={() => {
			if (hasReplResult) {
				dbManagerContent?.clearReplResult()
			} else {
				handleClose()
			}
		}}
		CloseIcon={hasReplResult ? ArrowLeft : undefined}
		noPadding
		overflow_y={false}
		fullScreen={false}
		titleClass="text-sm text-primary"
		id="db-manager-drawer"
	>
		{#if contentInput && ws && !uriState.connectConfirmed}
			<div class="flex flex-col items-start gap-3 p-4 text-sm text-primary">
				<p>
					Connect to <span class="font-semibold">{connectTargetLabel(contentInput)}</span> in
					workspace <span class="font-semibold">{ws}</span>?
				</p>
				<div class="flex gap-2">
					<Button variant="accent" unifiedSize="md" onClick={() => uriState.confirmConnect()}>
						Connect
					</Button>
					<Button variant="default" unifiedSize="md" onClick={handleClose}>Cancel</Button>
				</div>
			</div>
		{:else if contentInput && ws && roleSettled}
			{#key `${selectedDatatable}~${selectedRole ?? ''}`}
				<DBManagerContent
					bind:this={dbManagerContent}
					tabbed
					input={contentInput}
					workspace={uriState.workspace}
					datatableTree={uriState.isDatatableInput ? datatables.current : undefined}
					datatableTreeLoading={datatables.loading}
					onSelectDatatable={(dt) => (uriState.selectedDatatable = dt)}
					onSelectRole={(dt, role) => {
						// Setting the data table clears the role, so the order matters.
						uriState.selectedDatatable = dt
						uriState.selectedRole = role
					}}
					bind:pendingAction
					canManageDatatable={!!($superadmin || $userStore?.is_admin)}
					onDatatableAction={runDatatableAction}
					bind:workerTag={() => workerTag.tag, (v) => (workerTag.tag = v)}
					bind:hasReplResult
					bind:selectedSchemaKey={uriState.selectedSchema}
					bind:selectedTableKey={uriState.selectedTable}
					onImport={enableImportExport
						? (mode) => (
								(importTarget = undefined),
								(importDrawerOpen = true),
								(importBehavior = mode)
							)
						: undefined}
				></DBManagerContent>
			{/key}
		{/if}
		{#snippet titleExtra()}
			{@const mainPaneLeft = dbManagerContent?.dbManager()?.mainPaneLeft()}
			{@const tabs = dbManagerContent?.tabsModel()}
			<!-- `tabs` goes undefined while the content remounts on another data table, and this
				 block can still re-read it on its way out: every read below tolerates that. -->
			{#if tabs && mainPaneLeft}
				<!-- Floating tabs over the right pane, starting where it starts, and scrolling
					 sideways before they would run into the actions. -->
				<div
					class="absolute inset-y-0 right-28 flex items-center gap-1 overflow-x-auto scrollbar-subtle"
					style:left="{mainPaneLeft}px"
					role="tablist"
					{@attach wheelScrollsSideways}
				>
					{#each tabs?.tabs ?? [] as tab (tab.id)}
						{@const active = tab.id === tabs?.activeId}
						{@const Icon = TAB_KINDS.find((k) => k.kind === tab.kind)!.icon}
						{@const dropSide = dropTarget?.id === tab.id ? dropTarget.side : undefined}
						<!-- Moved only on drop: moving the dragged element mid-drag makes the browser
							 abandon the drag and snap it back. A bar shows where it will land. -->
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class={(active
								? 'group relative flex h-7 shrink-0 items-center rounded-md bg-surface-sunken text-xs font-medium text-emphasis'
								: 'group relative flex h-7 shrink-0 items-center rounded-md text-xs text-secondary hover:bg-surface-hover hover:text-primary') +
								(draggedTabId === tab.id ? ' opacity-50' : '')}
							draggable="true"
							animate:flip={{ duration: 150 }}
							ondragstart={(e) => {
								draggedTabId = tab.id
								e.dataTransfer?.setData('text/plain', tab.id)
								if (e.dataTransfer) e.dataTransfer.effectAllowed = 'move'
							}}
							ondragover={(e) => {
								if (!draggedTabId) return
								e.preventDefault()
								if (draggedTabId === tab.id) {
									dropTarget = undefined
									return
								}
								const rect = e.currentTarget.getBoundingClientRect()
								const side = e.clientX < rect.left + rect.width / 2 ? 'before' : 'after'
								if (dropTarget?.id !== tab.id || dropTarget.side !== side)
									dropTarget = { id: tab.id, side }
							}}
							ondrop={(e) => {
								e.preventDefault()
								if (draggedTabId && dropTarget)
									tabs?.move(draggedTabId, dropTarget.id, dropTarget.side)
								draggedTabId = undefined
								dropTarget = undefined
							}}
							ondragend={() => {
								draggedTabId = undefined
								dropTarget = undefined
							}}
							{@attach (el) => {
								if (active) el.scrollIntoView({ block: 'nearest', inline: 'nearest' })
							}}
						>
							{#if dropSide}
								<div
									class={'pointer-events-none absolute inset-y-1 w-0.5 rounded bg-surface-accent-primary ' +
										(dropSide === 'before' ? '-left-1' : '-right-1')}
								></div>
							{/if}
							<button
								role="tab"
								aria-selected={active}
								class="flex h-full items-center gap-1.5 pl-2.5 pr-1 max-w-48"
								title={tabLabel(tab)}
								onclick={() => tabs?.activate(tab.id)}
							>
								<Icon size={14} class="shrink-0" />
								<span class="truncate">{tabLabel(tab)}</span>
							</button>
							<button
								class={'mr-1 rounded p-0.5 text-hint hover:bg-surface-hover hover:text-primary ' +
									(active ? '' : 'opacity-0 group-hover:opacity-100')}
								title="Close tab"
								aria-label="Close {tabLabel(tab)} tab"
								onclick={() => tabs?.close(tab.id)}
							>
								<X size={12} />
							</button>
						</div>
					{/each}
					<DropdownV2
						enableFlyTransition
						items={TAB_KINDS.filter((k) => k.kind !== 'diagram' || diagramSupported).map((k) => ({
							displayName: k.label,
							icon: k.icon,
							action: () => {
								// A query opened from a data tab starts on that tab's table.
								const from = tabs?.active.kind === 'data' ? tabs.active : undefined
								tabs?.add(
									k.kind,
									k.kind === 'sql' && from?.table
										? {
												code: `SELECT * FROM ${quotedTableName(from.schema, from.table)}`
											}
										: {}
								)
								logFeatureUsage('db_manager', 'view_mode', { key: k.kind })
							}
						}))}
						btnId="db-manager-new-tab"
					>
						{#snippet buttonReplacement()}
							<div
								class="flex h-7 w-7 shrink-0 items-center justify-center rounded-md text-secondary hover:bg-surface-hover hover:text-primary"
								title="New tab"
							>
								<Plus size={14} />
							</div>
						{/snippet}
					</DropdownV2>
				</div>
			{/if}
		{/snippet}
		{#snippet actions()}
			{#if uriState.effectiveInput && ws}
				{@const input = uriState.effectiveInput}
				<!-- The hidden tag button anchors its picker under this menu's trigger. -->
				<div class="flex items-center">
					<DropdownV2
						enableFlyTransition
						items={() => [
							{
								displayName: workerTag.tag ? `Worker tag: ${workerTag.tag}` : 'Worker tag',
								icon: Tag,
								action: () => (workerTagOpen = true)
							},
							// A data table exports and imports from its row menu in the tree; a
							// plain database has no tree row to hold them.
							...(enableImportExport && !uriState.isDatatableInput
								? [
										{
											displayName: 'Export database',
											icon: Download,
											action: () => handleExportSchema()
										},
										{
											displayName: 'Import database',
											icon: Upload,
											action: () => ((importTarget = undefined), (importDrawerOpen = true))
										}
									]
								: [])
						]}
						btnId="db-manager-database-actions"
					/>
					<DbWorkerTagButton
						bind:tag={() => workerTag.tag, (v) => (workerTag.tag = v)}
						bind:open={workerTagOpen}
						hideTrigger
						{input}
						workspace={ws}
					/>
				</div>
			{/if}
			<Button
				loading={dbManagerContent?.isLoading() ?? false}
				on:click={refreshManager}
				startIcon={{ icon: RefreshCcw }}
				iconOnly
				title="Refresh"
				size="xs"
				color="light"
			/>
		{/snippet}
	</DrawerContent>
</Drawer>

{#if actionDatatable && ws}
	{#key actionDatatable}
		<DataTableMigrationsButton
			bind:this={migrationsModal}
			hideTrigger
			workspace={ws}
			datatable={actionDatatable}
			onSchemaChanged={refreshManager}
		/>
		{#if $enterpriseLicense && !isCloudHosted()}
			<DataTablePermissionsButton
				bind:this={permissionsDrawer}
				hideTrigger
				workspace={ws}
				datatable={actionDatatable}
				onSaved={refreshRoles}
			/>
		{/if}
	{/key}
{/if}

<Drawer bind:open={exportDrawerOpen} size="800px" offset={offset + 1}>
	<DrawerContent title="Export Schemas" on:close={() => (exportDrawerOpen = false)}>
		{#if exportResult}
			<div class="flex flex-col gap-2 h-full relative">
				<pre class="overflow-auto text-xs bg-surface-secondary p-4 rounded flex-1"
					>{exportResult}</pre
				>
				<Button
					size="xs"
					color="light"
					startIcon={{ icon: Copy }}
					wrapperClasses="absolute top-2 right-2"
					btnClasses="bg-surface-tertiary"
					on:click={() => {
						navigator.clipboard.writeText(exportResult)
						sendUserToast('Copied to clipboard')
					}}
				>
					Copy
				</Button>
			</div>
		{/if}
	</DrawerContent>
</Drawer>

<Drawer bind:open={importDrawerOpen} size="600px" offset={offset + 1}>
	<DrawerContent title="Import Database" on:close={() => (importDrawerOpen = false)}>
		<div class="flex flex-col gap-4">
			<Alert type="warning" title="Warning">
				This will import the schemas from the selected source into the current database. Existing
				tables with the same names may be affected.
			</Alert>
			<div class="flex flex-col gap-2">
				<span class="text-sm font-medium">Source database</span>
				<ResourcePicker
					datatableAsPgResource
					bind:value={importSource}
					resourceType="postgresql"
					workspace={ws}
				/>
			</div>
			<div class="flex flex-col gap-2">
				<span class="text-sm font-medium">Import mode</span>
				<Select
					items={[
						{ value: 'schema_only', label: 'Schema only' },
						...(isCloudHosted() || (!$superadmin && !$userStore?.is_admin)
							? []
							: [{ value: 'schema_and_data', label: 'Schema and data' }])
					]}
					bind:value={importBehavior}
				/>
			</div>
			{#if importBehavior === 'schema_and_data'}
				<Alert type="warning" title="Heavy operation">
					Importing schema and data will copy all rows from every table in the source database. This
					may take a long time and use significant storage space depending on the size of the
					source.
				</Alert>
			{/if}
			<Button
				disabled={!importSource}
				loading={importLoading}
				color="red"
				on:click={handleImportDatabase}
			>
				Import {importBehavior === 'schema_and_data' ? 'schemas and data' : 'schemas'} into current database
			</Button>
		</div>
	</DrawerContent>
</Drawer>
