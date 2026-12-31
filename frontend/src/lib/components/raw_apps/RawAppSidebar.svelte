<script lang="ts">
	import PanelSection, {
		SUBTLE_PANEL_TITLE
	} from '../apps/editor/settingsPanel/common/PanelSection.svelte'
	import type { Runnable } from './utils'
	import { WMILL_TS_PATH } from './utils'
	import RawAppInlineScriptPanelList from './RawAppInlineScriptPanelList.svelte'
	import FileExplorer from '../FileExplorer.svelte'
	import { Plus, FilePlus, FolderPlus, Camera, Package } from 'lucide-svelte'
	import Popover from '../meltComponents/Popover.svelte'
	import type { Modules } from './RawAppModules.svelte'
	import RawAppModules from './RawAppModules.svelte'
	import RawAppHistoryList from './RawAppHistoryList.svelte'
	import type { RawAppHistoryManager } from './RawAppHistoryManager.svelte'
	import Button from '../common/button/Button.svelte'
	import RawAppDataTableList from './RawAppDataTableList.svelte'
	import type { DataTableRef } from './dataTableRefUtils'
	import RawAppDataTableDrawer from './RawAppDataTableDrawer.svelte'
	import RawAppSharedUiDrawer from './RawAppSharedUiDrawer.svelte'

	interface Props {
		runnables: Record<string, Runnable>
		/** Read-only; the editor switches selection through `onSelectRunnable`. */
		selectedRunnable: string | undefined
		files: Record<string, string>
		modules?: Modules
		onSelectRunnable?: (key: string) => void
		onEditRunnable: (key: string) => void
		onDeleteRunnable: (key: string) => void
		onSelectPath?: (path: string) => void
		/** Read-only; the editor switches selection through `onSelectPath`. */
		selectedDocument: string | undefined
		historyManager?: RawAppHistoryManager
		historySelectedId?: number | undefined
		onHistorySelect?: (id: number) => void
		onHistorySelectCurrent?: () => void
		onManualSnapshot?: () => void
		dataTableRefs?: DataTableRef[]
		onDataTableRefsChange?: (refs: DataTableRef[]) => void
		/** Default datatable for new tables */
		defaultDatatable?: string | undefined
		/** Default schema for new tables */
		defaultSchema?: string | undefined
		onDefaultChange?: (datatable: string | undefined, schema: string | undefined) => void
		/** The role the app uses each data table through, by data table name */
		datatableRoles?: Record<string, string>
		/** `roleChanged` names the data tables now used through another role than before. */
		onDatatableRolesChange?: (
			roles: Record<string, string> | undefined,
			roleChanged: Set<string>
		) => void
	}

	let {
		runnables = $bindable(),
		selectedRunnable,
		files = $bindable({}),
		modules,
		onSelectRunnable,
		onEditRunnable,
		onDeleteRunnable,
		onSelectPath,
		selectedDocument,
		historyManager,
		historySelectedId,
		onHistorySelect,
		onHistorySelectCurrent,
		onManualSnapshot,
		dataTableRefs = [],
		onDataTableRefsChange,
		defaultDatatable = undefined,
		defaultSchema = undefined,
		onDefaultChange,
		datatableRoles = undefined,
		onDatatableRolesChange
	}: Props = $props()

	let dataTableDrawer: RawAppDataTableDrawer | undefined = $state()
	let selectedDataTableIndex: number | undefined = $state(undefined)
	let sharedUiDrawer: RawAppSharedUiDrawer | undefined = $state()

	function handleAddDataTables(
		refs: DataTableRef[],
		browsedRoles: Record<string, string>,
		roleChanged: Set<string>
	) {
		onDataTableRefsChange?.([
			...dataTableRefs.filter((r) => !roleChanged.has(r.datatable)),
			...refs
		])
		if (Object.keys(browsedRoles).length > 0) {
			onDatatableRolesChange?.({ ...datatableRoles, ...browsedRoles }, roleChanged)
		}
	}

	function handleRemoveDataTable(index: number) {
		onDataTableRefsChange?.(dataTableRefs.filter((_, i) => i !== index))
		if (selectedDataTableIndex === index) {
			selectedDataTableIndex = undefined
		}
	}

	function handleSelectDataTable(ref: DataTableRef, index: number) {
		selectedDataTableIndex = selectedDataTableIndex === index ? undefined : index
		if (selectedDataTableIndex === index) {
			dataTableDrawer?.openDrawerWithRef(ref)
		}
	}

	let fileExplorer: FileExplorer | undefined = $state()
	let packagesOpen = $state(false)
</script>

<PanelSection
	size="sm"
	fullHeight={false}
	title="Frontend"
	titleClass={SUBTLE_PANEL_TITLE}
	id="app-editor-frontend-panel"
>
	{#snippet action()}
		<div class="flex items-center">
			<Button
				onClick={() => fileExplorer?.handleAddFileBesideSelection()}
				title="New file beside the selected one"
				aria-label="New file"
				unifiedSize="xs"
				variant="subtle"
				startIcon={{ icon: FilePlus }}
				iconOnly
			/>
			<Button
				onClick={() => fileExplorer?.handleAddFolderBesideSelection()}
				title="New folder beside the selected file"
				aria-label="New folder"
				unifiedSize="xs"
				variant="subtle"
				startIcon={{ icon: FolderPlus }}
				iconOnly
			/>
			<Button
				onClick={() => sharedUiDrawer?.openDrawer()}
				title="Browse the workspace shared ui/ folder"
				unifiedSize="xs"
				variant="subtle"
				btnClasses="w-5 px-0 text-xs"
			>
				ui/
			</Button>
			<Popover
				bind:isOpen={packagesOpen}
				placement="right-start"
				openFocus="#app-editor-frontend-panel-modules input"
				contentClasses="w-80 max-w-[calc(100vw-2rem)] max-h-[min(32rem,80vh)] overflow-y-auto border border-border-light"
			>
				{#snippet triggerButton(props)}
					<Button
						{...props}
						aria-label="Frontend packages"
						title="Frontend packages ({Object.keys(modules?.installed ?? {}).length})"
						variant="subtle"
						unifiedSize="xs"
						startIcon={{ icon: Package }}
						iconOnly
						selected={packagesOpen}
					/>
				{/snippet}
				{#snippet content()}
					<RawAppModules {modules} />
				{/snippet}
			</Popover>
		</div>
	{/snippet}
	<FileExplorer
		bind:this={fileExplorer}
		bind:files
		selectedPath={selectedDocument}
		{onSelectPath}
		extraNodes={[{ name: 'wmill.ts', path: WMILL_TS_PATH, isFolder: false }]}
		hideHeader
	/>
</PanelSection>

<RawAppInlineScriptPanelList
	{selectedRunnable}
	bind:runnables
	onSelect={onSelectRunnable}
	onEdit={onEditRunnable}
	onDelete={onDeleteRunnable}
/>

<RawAppDataTableList
	{dataTableRefs}
	{defaultDatatable}
	{defaultSchema}
	roles={datatableRoles}
	onAdd={() => dataTableDrawer?.openDrawer()}
	onRemove={handleRemoveDataTable}
	onSelect={handleSelectDataTable}
	{onDefaultChange}
	selectedIndex={selectedDataTableIndex}
/>
<RawAppDataTableDrawer
	bind:this={dataTableDrawer}
	onAdd={handleAddDataTables}
	existingRefs={dataTableRefs}
	roles={datatableRoles}
/>
<RawAppSharedUiDrawer bind:this={sharedUiDrawer} />

{#if historyManager && onHistorySelect && onManualSnapshot}
	<PanelSection
		fullHeight={false}
		size="sm"
		title="History"
		collapsible
		initiallyCollapsed
		titleClass={SUBTLE_PANEL_TITLE}
		id="app-editor-history-panel"
	>
		{#snippet action()}
			<div class="flex items-center gap-2">
				<span class="text-2xs text-tertiary">{historyManager.allEntries.length}/50</span>
				<Button
					unifiedSize="xs"
					variant="subtle"
					on:click={onManualSnapshot}
					btnClasses="px-1 gap-0.5"
					title="Create a new snapshot"
				>
					<Plus size={12} />
					<Camera size={12} />
				</Button>
			</div>
		{/snippet}
		<RawAppHistoryList
			entries={historyManager.allEntries}
			branches={historyManager.allBranches}
			selectedId={historySelectedId}
			onSelect={onHistorySelect}
			onSelectCurrent={onHistorySelectCurrent}
		/>
	</PanelSection>
{/if}
