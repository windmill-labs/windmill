<script lang="ts">
	import { Alert, Badge, Button, Drawer, DrawerContent } from '$lib/components/common'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import DraftSyncConflictModal from '$lib/components/common/confirmationModal/DraftSyncConflictModal.svelte'
	import StaleDraftModal from '$lib/components/common/confirmationModal/StaleDraftModal.svelte'
	import AutosaveIndicator from '$lib/components/AutosaveIndicator.svelte'
	import DiffDrawer from '$lib/components/DiffDrawer.svelte'
	import type Editor from '$lib/components/Editor.svelte'
	import ScriptEditor from '$lib/components/ScriptEditor.svelte'
	import { ScriptService, type NewScript, type Script } from '$lib/gen'
	import { inferArgs } from '$lib/infer'
	import { DiffIcon, ExternalLink, Loader2, Rocket, Settings } from 'lucide-svelte'
	import ScriptRuntimeSettings from '$lib/components/itemSettings/ScriptRuntimeSettings.svelte'
	import { importsWorkspaceScripts, warnAfterDedicatedDeploy } from '$lib/workspaceImports'
	import ScriptSettingsBadges from '$lib/components/ScriptSettingsBadges.svelte'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { emptySchema, sendUserToast } from '$lib/utils'
	import { beforeNavigate } from '$app/navigation'
	import { createEventDispatcher, getContext, tick } from 'svelte'
	import { get } from 'svelte/store'
	import { fade } from 'svelte/transition'
	import WorkerTagSelect from '$lib/components/WorkerTagSelect.svelte'
	import type { FlowEditorContext } from '../types'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useTriggerDraftSync } from '$lib/components/triggers/useTriggerDraftSync.svelte'
	import { schemaAsEditorMounts } from '$lib/scriptEditorSchema'
	import { UserDraft, draftValuesEqual } from '$lib/userDraft.svelte'
	import { runResetToDeployed } from '$lib/userDraftToast'
	import { UserDraftDbSyncer } from '$lib/userDraftDbSyncer.svelte'
	import { deployDraft, draftBaseIsStale, fetchDraftBaseStale } from '$lib/utils_draft_deploy'
	import { canEditItem } from '$lib/editRights'
	import { capabilitiesIn } from '$lib/roleCapabilities'
	import { userStore, userWorkspaces } from '$lib/stores'
	import { getUserExt } from '$lib/user'
	import { settleDraft } from '../linkedAgentDrafts'
	import { getLinkedDraftsContext } from '../linkedDrafts.svelte'

	/** What the full script editor keeps in a script's draft, so either editor opens the other's. */
	type EditedScript = NewScript & Partial<Omit<Script, keyof NewScript>> & { no_deployed?: boolean }

	const operatingWorkspace = useOperatingWorkspace()

	let drawer: Drawer | undefined = $state()

	const dispatch = createEventDispatcher<{ save: { path: string } }>()

	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	/** The flow's own deploy can follow a renamed script. */
	const inFlow = !!getLinkedDraftsContext()
	let opWs = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)

	/** Fixed at open: the workspace a session operates in can change under an open drawer. */
	let target = $state<{ path: string; workspace: string } | undefined>(undefined)
	let script = $state<EditedScript | undefined>(undefined)
	/** Unset for a script never deployed, whose draft has nothing to be compared or reset to. */
	let deployed = $state<EditedScript | undefined>(undefined)
	let loading = $state(true)
	let loadedFromDraft = $state(false)
	let canWrite = $state(true)
	let deploying = $state(false)
	let confirmStaleOpen = $state(false)
	/** Set when the drawer opens on a draft older than the deployed version, as the full editor says. */
	let outdated = $state<{ savedAt?: string; base?: string } | undefined>(undefined)
	let onDeployed: (() => void) | undefined = undefined
	/** Remounts the editor on a script it did not write itself: it only follows its own edits. */
	let mount = $state(0)
	let editor = $state<Editor | undefined>(undefined)
	let openSeq = 0
	/** Deploys still running, by workspace and path: they outlive a closed drawer. */
	const deploys = new Map<string, Promise<void>>()

	const query = $derived(target && { ...target, itemKind: 'script' as const })

	const draftOnly = $derived(script?.no_deployed === true)
	const renamedTo = $derived(
		script && target && script.path !== target.path ? script.path : undefined
	)

	// Every edit is saved to the user's draft, which test runs use, as in the agent editor.
	const sync = useTriggerDraftSync({
		itemKind: 'script',
		path: () => target?.path ?? '',
		workspace: () => target?.workspace,
		// The server refuses a draft of a script the user cannot write.
		drawerLoading: () => loading || !canWrite,
		getCfg: () => (script ? $state.snapshot(script) : undefined),
		applyCfg: (cfg) => {
			script = cfg as EditedScript
			mount++
		},
		deployed: () => deployed
	})
	const hasDraft = $derived(draftOnly || sync.hasDraft)

	/** Open the workspace script at `path` on the user's draft of it, if any. `cb` runs once a new
	 *  version is deployed from here. `settings` opens its runtime settings on top. */
	export async function openDrawer(
		path: string,
		cb?: () => void,
		opts: { settings?: boolean } = {}
	): Promise<void> {
		await open({ path, workspace: opWs! }, cb, opts.settings)
	}

	async function open(
		at: { path: string; workspace: string },
		cb?: () => void,
		settings = false
	): Promise<void> {
		const seq = ++openSeq
		const { path, workspace } = at
		loading = true
		script = undefined
		deployed = undefined
		deploying = false
		confirmStaleOpen = false
		outdated = undefined
		target = { path, workspace }
		onDeployed = cb
		drawer?.openDrawer?.()
		try {
			// Its deploy deletes the draft at the end, along with any edit made to it until then.
			await deploys.get(`${workspace}/${path}`)
			if (seq !== openSeq) return
			// An edit made here moments ago may still be on its way. One the server refused stays
			// pending, and is what to open on: the conflict dialog below then offers the choice.
			const key = { workspace, itemKind: 'script' as const, path }
			await UserDraftDbSyncer.flush(key)
			const unsaved = UserDraftDbSyncer.peekPending(key)?.value as Partial<EditedScript> | undefined
			const [response, user] = await Promise.all([
				ScriptService.getScriptByPath({ workspace, path, getDraft: true }),
				getUserExt(workspace).catch(() => undefined)
			])
			if (seq !== openSeq) return
			const { draft, ...base } = response as typeof response & { draft?: Partial<EditedScript> }
			// As the full script editor builds both, so a draft from either compares equal in the other.
			const parent_hash = base.is_draft ? base.draft_base : base.hash
			const schema = base.no_deployed
				? undefined
				: await schemaAsEditorMounts(base.language, base.content ?? '', base.schema, base.kind)
			if (seq !== openSeq) return
			deployed = base.no_deployed ? undefined : ({ ...base, schema, parent_hash } as EditedScript)
			script = {
				...base,
				...(unsaved ?? draft),
				no_deployed: base.no_deployed,
				parent_hash
			} as EditedScript
			loadedFromDraft = !!base.is_draft
			canWrite = canEditItem(
				'script',
				path,
				base.extra_perms,
				user ?? get(userStore) ?? undefined,
				capabilitiesIn(
					user,
					get(userWorkspaces).find((w) => w.id === workspace)
				)
			)
			// It also clears a conflict, which stands as long as the refused edit does.
			if (!unsaved) {
				UserDraftDbSyncer.recordRemoteSync(key, base.draft_saved_at as string | undefined)
			}
			// A refused edit already asks which version to go on with.
			if (canWrite && !unsaved && draftBaseIsStale('script', response)) {
				outdated = { savedAt: base.draft_saved_at, base: base.draft_base }
			}
			mount++
			loading = false
			if (settings) settingsDrawer?.openDrawer()
			await sync.maybeRestore()
		} catch (e) {
			if (seq !== openSeq) return
			drawer?.closeDrawer()
			sendUserToast(`Could not open ${path}: ${e?.body ?? e?.message ?? e}`, true)
		}
	}

	/** Land what is in the editor in the draft. It reports typing after a pause, so the last
	 *  keystrokes may only be in it. Resolves once the save can be flushed. */
	async function saveTyped() {
		if (!script || !target || !canWrite || loading) return
		const { path, workspace } = target
		// Through the editor's own change event, which knows whether a module's tab is showing.
		editor?.flushPendingChanges()
		await tick()
		if (!script || target?.path !== path || target.workspace !== workspace) return
		if (!deployed || sync.hasDraft) {
			if (!sync.draft || !draftValuesEqual(sync.draft, script)) {
				UserDraft.save('script', path, $state.snapshot(script), { workspace })
			}
		} else if (sync.draft && !draftValuesEqual(sync.draft, sync.deployed)) {
			// Back at the deployed version: the sync drops such a draft after a delay, which a close
			// would not leave it.
			sync.discard(path, sync.deployed)
		}
		// The draft store hands a write to the syncer from an effect.
		await tick()
	}

	// Leaving the page unmounts the drawer without closing it.
	beforeNavigate(() => void saveTyped())

	async function onClose() {
		const closed = target
		if (!closed) return
		const seq = ++openSeq
		confirmStaleOpen = false
		outdated = undefined
		if (deploying) {
			// The deploy goes on by itself. It has the last edits, and saving them again would bring
			// back the draft it deletes.
			deploying = false
			target = undefined
			script = undefined
			return
		}
		await saveTyped()
		if (seq === openSeq) {
			target = undefined
			script = undefined
		}
		try {
			await settleDraft('script', closed.path, closed.workspace)
		} catch (e) {
			// Nothing else says that the last edits did not make it.
			sendUserToast(e.message, true)
		}
	}

	async function resetToDeployed() {
		if (!target || !deployed) return
		// The next draft starts from the latest version, not from the one this draft did.
		deployed.parent_hash = deployed.hash
		await sync.resetToDeployed(target.path)
	}

	/** The version that refused the save, in place of this tab's edits. */
	async function loadFromServer() {
		if (!query) return
		const { path, workspace } = query
		await UserDraftDbSyncer.quiesce(query)
		UserDraftDbSyncer.dropPending(query)
		UserDraft.forgetLocal('script', path, { workspace })
		await open({ path, workspace }, onDeployed)
	}

	/** Deploy the draft as the flow's deploy dialog does, so what the drawer does not show (draft
	 *  triggers, the identity it runs as) goes with it. The drawer can be closed, and opened on
	 *  another script, meanwhile. */
	async function deploy(overNewer = false) {
		if (!script || !target || deploying) return
		const key = `${target.workspace}/${target.path}`
		const run = runDeploy(script, target, overNewer)
		deploys.set(key, run)
		await run
		deploys.delete(key)
	}

	async function runDeploy(
		edited: EditedScript,
		{ path, workspace }: { path: string; workspace: string },
		overNewer: boolean
	) {
		const seq = openSeq
		const deployedCb = onDeployed
		const neverDeployed = draftOnly
		deploying = true
		try {
			await saveTyped()
			edited.schema = (edited.schema as any)?.properties ? edited.schema : emptySchema()
			try {
				const inferred = await inferArgs(
					edited.language,
					edited.content,
					edited.schema as any,
					edited.kind === 'preprocessor' ? 'preprocessor' : undefined
				)
				if (edited.kind !== 'preprocessor') {
					edited.auto_kind = inferred?.auto_kind || undefined
					edited.has_preprocessor = inferred?.has_preprocessor || undefined
				}
			} catch {
				sendUserToast(`Could not parse code, are you sure it is valid?`, true)
			}
			const { language, content, dedicated_worker } = edited
			UserDraft.save('script', path, $state.snapshot(edited), { workspace })
			await tick()
			await settleDraft('script', path, workspace)
			if (!overNewer && !neverDeployed && (await fetchDraftBaseStale('script', path, workspace))) {
				if (seq !== openSeq) {
					throw new Error('a newer version was deployed since your draft began. It is kept.')
				}
				confirmStaleOpen = true
				return
			}
			const result = await deployDraft('script', path, workspace)
			if (!result.success) throw new Error(result.error)
			UserDraft.forgetLocal('script', path, { workspace })
			if (dedicated_worker) {
				warnAfterDedicatedDeploy('script', path, importsWorkspaceScripts(language, content))
			}
			deployedCb?.()
			dispatch('save', { path })
			if (seq !== openSeq) {
				sendUserToast(`Deployed ${path}`)
				return
			}
			target = undefined
			script = undefined
			drawer?.closeDrawer()
		} catch (e) {
			sendUserToast(`Could not deploy ${path}: ${e?.body ?? e?.message ?? e}`, true)
		} finally {
			if (seq === openSeq) deploying = false
		}
	}

	let diffDrawer: DiffDrawer | undefined = $state()
	let args = $state({})
	let displayEditor = $state(true)
	let settingsDrawer: Drawer | undefined = $state()

	async function openDiff() {
		await saveTyped()
		if (!deployed || !script) return
		settingsDrawer?.closeDrawer()
		displayEditor = false
		diffDrawer?.openDrawer()
		diffDrawer?.setDiff({
			mode: 'simple',
			original: $state.snapshot(deployed) as any,
			current: $state.snapshot(script) as any,
			title: 'Deployed <> Draft',
			button: {
				text: 'Reset to deployed',
				onClick: () => {
					void resetToDeployed()
					diffDrawer?.closeDrawer()
				}
			}
		})
	}
</script>

<Drawer bind:this={drawer} size="1200px" on:close={onClose}>
	<!-- Inside the portalled drawer: rendered where this component is mounted, the modal is trapped
	     under it by any positioned ancestor with its own z-index (the flow editor's split panes). -->
	<ConfirmationModal
		open={confirmStaleOpen}
		title="A newer version was deployed"
		confirmationText="Deploy anyway"
		on:canceled={() => (confirmStaleOpen = false)}
		on:confirmed={() => {
			confirmStaleOpen = false
			void deploy(true)
		}}
	>
		<span class="text-xs text-secondary">
			Your draft started from an older version of this script. Deploying it replaces the newer one.
		</span>
	</ConfirmationModal>
	{#if query && deployed && !loading}
		<StaleDraftModal
			bind:isOpen={() => !!outdated, (open) => !open && (outdated = undefined)}
			itemKind="script"
			draftSavedAt={outdated?.savedAt}
			draftBaseVersion={outdated?.base}
			deployedAt={deployed.created_at}
			deployedHeadVersion={deployed.hash}
			deployedBy={deployed.created_by}
			onLoadLatestDeploy={() =>
				runResetToDeployed({ ...query, onResetToDeployed: resetToDeployed })}
			onViewDiff={openDiff}
		/>
	{/if}
	{#if query}
		<DraftSyncConflictModal
			{query}
			onLoadFromServer={loadFromServer}
			getLocalDraft={() => $state.snapshot(script)}
		/>
	{/if}
	<DrawerContent
		title={target?.path ?? 'Script editor'}
		noPadding
		forceOverflowVisible
		fullScreen
		on:close={() => drawer?.closeDrawer()}
	>
		{#if script && !loading && displayEditor}
			<div class="flex flex-col h-full" inert={deploying}>
				{#if !canWrite}
					<Alert type="warning" size="xs" title="Read-only" class="m-2">
						You cannot edit this script. Changes made here are not saved.
					</Alert>
				{/if}
				<div class="grow min-h-0">
					{#key mount}
						<ScriptEditor
							workspaceOverride={target?.workspace}
							showCaptures={false}
							bind:editor
							on:saveDraft={async () => {
								await saveTyped()
								if (target)
									void UserDraftDbSyncer.flush({
										workspace: target.workspace,
										itemKind: 'script',
										path: target.path
									})
							}}
							noSyncFromGithub
							lang={script.language}
							path={script.path}
							autoKind={script.auto_kind}
							tag={script.tag}
							fixedOverflowWidgets={false}
							bind:code={script.content}
							bind:schema={script.schema}
							bind:modules={script.modules}
							{args}
						>
							{#snippet editorBarRight()}
								<div>
									<WorkerTagSelect
										bind:tag={() => script?.tag, (v) => script && (script.tag = v)}
										workspaceId={target?.workspace}
									/>
								</div>
							{/snippet}
						</ScriptEditor>
					{/key}
				</div>
			</div>
		{:else}
			<div
				out:fade={{ duration: 200 }}
				class="absolute inset-0 center-center flex-col bg-surface text-primary border"
			>
				<Loader2 class="animate-spin" size={16} />
				<span class="text-xs mt-1">Loading</span>
			</div>
		{/if}
		{#snippet actions()}
			{#if script && target && !loading}
				{#if canWrite}
					<AutosaveIndicator
						workspace={target.workspace}
						itemKind="script"
						path={target.path}
						{draftOnly}
						onResetToDeployed={resetToDeployed}
						{loadedFromDraft}
						alwaysSaves
					/>
				{/if}
				<ScriptSettingsBadges settings={script} onclick={() => settingsDrawer?.openDrawer()} />
				<Tooltip>
					<Button
						variant="default"
						unifiedSize="sm"
						iconOnly
						startIcon={{ icon: Settings }}
						aria-label="Runtime settings"
						onClick={() => settingsDrawer?.openDrawer()}
					/>
					{#snippet text()}Runtime settings (concurrency, cache, timeout, ...){/snippet}
				</Tooltip>
				<Tooltip>
					<Button
						variant="default"
						unifiedSize="sm"
						iconOnly
						startIcon={{ icon: ExternalLink }}
						aria-label="Open in the full script editor"
						href={`/scripts/edit/${target.path}?workspace=${encodeURIComponent(target.workspace)}`}
						target="_blank"
					/>
					{#snippet text()}Open in the full script editor{/snippet}
				</Tooltip>
				<Tooltip disablePopup={!draftOnly && hasDraft}>
					<Button
						variant="default"
						unifiedSize="sm"
						startIcon={{ icon: DiffIcon }}
						disabled={draftOnly || !hasDraft}
						onClick={openDiff}
					>
						Diff
					</Button>
					{#snippet text()}
						{draftOnly
							? 'Deploy this script once to compare against the deployed version'
							: 'No changes to compare'}
					{/snippet}
				</Tooltip>
				{#if canWrite}
					<Tooltip disablePopup={hasDraft && !renamedTo}>
						<Button
							variant="accent"
							unifiedSize="sm"
							startIcon={{ icon: Rocket }}
							loading={deploying}
							disabled={!hasDraft || !!renamedTo}
							onClick={() => void deploy()}
						>
							Deploy
						</Button>
						{#snippet text()}
							{renamedTo
								? `This draft renames the script to ${renamedTo}. ${
										inFlow
											? 'Deploy it with the flow, which moves its steps to the new path.'
											: 'Deploy it from the full script editor, then point what uses it to the new path.'
									}`
								: 'No changes to deploy'}
						{/snippet}
					</Tooltip>
				{:else}
					<Badge color="gray">Read-only</Badge>
				{/if}
			{/if}
		{/snippet}
	</DrawerContent>
</Drawer>

<DiffDrawer bind:this={diffDrawer} on:close={() => (displayEditor = true)} />

<Drawer bind:this={settingsDrawer} size="600px">
	<DrawerContent title="Runtime settings" on:close={() => settingsDrawer?.closeDrawer()}>
		{#if script}
			<div class="flex flex-col gap-4">
				<p class="text-xs text-secondary">
					These settings are part of your draft and apply once you deploy the script.
				</p>
				<ScriptRuntimeSettings
					{script}
					workspaceId={target?.workspace}
					usesWorkspaceScripts={script.dedicated_worker
						? importsWorkspaceScripts(script.language, script.content)
						: undefined}
				/>
			</div>
		{/if}
		{#snippet actions()}
			<Button variant="default" on:click={() => settingsDrawer?.closeDrawer()}>Done</Button>
		{/snippet}
	</DrawerContent>
</Drawer>
