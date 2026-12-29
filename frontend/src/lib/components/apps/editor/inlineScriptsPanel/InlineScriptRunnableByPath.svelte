<script lang="ts">
	import { createBubbler, stopPropagation } from 'svelte/legacy'

	const bubble = createBubbler()
	import { Alert, Button, CopyButton, Drawer, DrawerContent } from '$lib/components/common'
	import IconedPath from '$lib/components/IconedPath.svelte'
	import WorkspaceItemKindIcon from '$lib/components/WorkspaceItemKindIcon.svelte'
	import RunnableReferenceHeader from '$lib/components/flows/common/RunnableReferenceHeader.svelte'
	import { scriptHashItems } from '$lib/components/flows/common/scriptHashItems'
	import WorkspaceScriptSettingsDrawer from '$lib/components/flows/content/WorkspaceScriptSettingsDrawer.svelte'
	import ScriptSettingsBadges from '$lib/components/ScriptSettingsBadges.svelte'
	import FlowStepCode from '$lib/components/flows/content/FlowStepCode.svelte'
	import FlowGraphViewer, { type FlowStepSelection } from '$lib/components/FlowGraphViewer.svelte'
	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import FlowModuleScript from '$lib/components/flows/content/FlowModuleScript.svelte'
	import FlowPathViewer from '$lib/components/flows/content/FlowPathViewer.svelte'
	import {
		copyToClipboard,
		emptySchema,
		getHubFlowIdFromPath,
		isHubFlowPath,
		sendUserToast,
		type Item
	} from '$lib/utils'
	import { getContext, onDestroy, type Snippet, untrack } from 'svelte'
	import type {
		ConnectedAppInput,
		RowAppInput,
		RunnableByPath,
		StaticAppInput,
		UserAppInput,
		CtxAppInput
	} from '../../inputType'
	import type { AppViewerContext } from '../../types'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { createEventDispatcher } from 'svelte'
	import { deepEqual } from 'fast-equals'
	import { computeFields } from './utils'
	import type { Schema } from '$lib/common'
	import { inferArgs, loadSchema } from '$lib/infer'
	import AppRunButton from './AppRunButton.svelte'
	import { flowPathToHref, getScriptByPath, scriptPathToHref } from '$lib/scripts'
	import { hubBaseUrlStore } from '$lib/stores'
	import { autoPlacement } from '@floating-ui/core'
	import { Copy, Expand, ExternalLink, Eye, GitFork, Pen, RefreshCw, Trash } from 'lucide-svelte'
	import { get } from 'svelte/store'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import ScriptEditorDrawer from '$lib/components/flows/content/ScriptEditorDrawer.svelte'
	import FlowEditorDrawer from '$lib/components/flows/content/FlowEditorDrawer.svelte'
	import { ResourceService, ScriptService, type OpenFlow, type Script } from '$lib/gen'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import { summarizeAgentBrain, type AgentTool } from '$lib/components/flows/agentResourceUtils'
	import { agentRunnableSchema } from '$lib/components/raw_apps/agentRunnable'
	import { agentMemoryMode } from '$lib/components/flows/agentFormFields'
	import { loadHubFlowPreview } from '$lib/hub'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import SourceLoadError, {
		sourceLoadFailure,
		type SourceLoadFailure
	} from '$lib/components/SourceLoadError.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()

	interface Props {
		runnable: RunnableByPath
		fields:
			| Record<
					string,
					StaticAppInput | ConnectedAppInput | RowAppInput | UserAppInput | CtxAppInput
			  >
			| undefined
		id: string
		rawAppTabs?: Snippet<
			[
				source: Snippet,
				reference: Snippet,
				edits: Item[],
				actions: Item[],
				language?: Script['language'],
				tools?: Snippet
			]
		>
		hubFlowPreview?: OpenFlow | undefined
		sourceFailure?: SourceLoadFailure
	}

	let {
		runnable = $bindable(),
		fields = $bindable(),
		id,
		rawAppTabs,
		hubFlowPreview = $bindable(undefined),
		sourceFailure = $bindable(undefined)
	}: Props = $props()

	const viewerContext = getContext<AppViewerContext>('AppViewerContext')

	let drawerFlowViewer: Drawer | undefined = $state(undefined)
	let flowPath: string = $state('')
	let expandedStep = $state<FlowStepSelection>({})
	let drawerShowsHubFlow = $state(false)
	let hubFlowId = $derived(getHubFlowIdFromPath(runnable.path))
	let workspaceScript = $state.raw<Script>()
	let latestHash = $state<string>()
	let scriptViewer = $state<FlowStepCode>()
	let scriptSettingsDrawer: WorkspaceScriptSettingsDrawer | undefined = $state()
	const kind = $derived(runnable.runType === 'hubscript' ? 'script' : runnable.runType)
	const rawApps = $derived(rawAppTabs !== undefined)
	const triggerNode = $derived(rawApps ? appCall : true)
	const graphProps = $derived({
		fillAvailableHeight: true,
		closableDetails: rawApps,
		noBorder: rawApps,
		onExpand: rawApps ? expandSelectedStep : undefined,
		capToAvailableHeight: rawApps,
		minHeight: rawApps ? 0 : undefined
	})
	const fromHub = $derived(runnable.path.startsWith('hub/'))
	const isWorkspaceScript = $derived(rawApps && runnable.runType === 'script' && !fromHub)
	const pinnedHash = $derived(isWorkspaceScript ? runnable.hash : undefined)
	const canEditScript = $derived(isWorkspaceScript && $roleCaps.code && !sourceFailure)
	const sourceHref = $derived(
		fromHub
			? kind === 'flow'
				? flowPathToHref(runnable.path, $hubBaseUrlStore)
				: scriptPathToHref(runnable.path, $hubBaseUrlStore)
			: `/${kind}s/get/${pinnedHash ?? runnable.path}?workspace=${$operatingWorkspace}`
	)

	// Key to force re-mounting of viewer components (bypasses FlowModuleScript cache)
	let refreshKey = $state(0)

	let scriptEditorDrawer: ScriptEditorDrawer | undefined = $state(undefined)
	let flowEditorDrawer: FlowEditorDrawer | undefined = $state(undefined)

	const dispatch = createEventDispatcher()

	function syncFields(schema: Schema) {
		fields = computeFields(schema, rawApps, fields ?? {}, { preserveSources: rawApps })
	}

	let destroyed = false
	onDestroy(() => (destroyed = true))

	// Once unmounted (a rename remounts under the new ID), `fields` no longer reaches the function:
	// a late answer would update its schema alone, and the next mount would see nothing to sync.
	function isStale(runnable: RunnableByPath) {
		return destroyed || lastRunnable !== runnable
	}

	async function refreshScript(runnable: RunnableByPath) {
		hubFlowPreview = undefined
		const hash = pinnedHash
		const workspace = $operatingWorkspace
		try {
			const latest = isWorkspaceScript
				? await ScriptService.getScriptByPath({ workspace: workspace!, path: runnable.path })
				: undefined
			if (isStale(runnable) || hash !== pinnedHash) return
			// Before the locked version loads: when it is missing, the menu still offers this one.
			latestHash = latest?.hash
			const script =
				hash && hash !== latest?.hash
					? await ScriptService.getScriptByHash({ workspace: workspace!, hash })
					: latest
			const loaded = script ?? (await getScriptByPath(runnable.path, workspace))
			if (isStale(runnable) || hash !== pinnedHash) return
			workspaceScript = script
			const schema = loaded.schema ?? emptySchema()
			if (!deepEqual(runnable.schema, schema)) {
				runnable.schema = schema
				if (!runnable.schema.order) {
					runnable.schema.order = Object.keys(runnable.schema.properties ?? {})
				}
				syncFields(schema)
			}
		} catch (e) {
			if (isStale(runnable) || hash !== pinnedHash) return
			const failure = sourceLoadFailure(e)
			sourceFailure = failure === 'missing' && latestHash ? 'missingVersion' : failure
			console.error(e)
		}
	}

	async function refreshFlow(runnable: RunnableByPath) {
		hubFlowPreview = undefined
		try {
			const hubFlowId = getHubFlowIdFromPath(runnable.path)
			if (hubFlowId !== undefined) {
				const flow = await loadHubFlowPreview(hubFlowId)
				if (isStale(runnable)) return
				if (!flow) {
					sourceFailure = 'missing'
					return
				}

				hubFlowPreview = flow
				const { schema } = flow
				if (!deepEqual(runnable.schema, schema)) {
					runnable.schema = schema
					if (!runnable.schema.order) {
						runnable.schema.order = Object.keys(runnable.schema.properties ?? {})
					}
					syncFields(schema)
				}
				return
			}

			const loaded = await loadSchema($operatingWorkspace ?? '', runnable.path, 'flow')
			if (isStale(runnable)) return
			const schema = loaded?.schema ?? emptySchema()
			if (!deepEqual(runnable.schema, schema)) {
				runnable.schema = schema
				if (!runnable.schema.order) {
					runnable.schema.order = Object.keys(runnable.schema.properties ?? {})
				}
				syncFields(schema)
			}
		} catch (e) {
			if (isStale(runnable)) return
			sourceFailure = sourceLoadFailure(e)
			console.error(e)
		}
	}

	let agentInfo:
		| {
				description?: string
				rows: { label: string; value: string }[]
				tools: string[]
				memoryOff: boolean
		  }
		| undefined = $state()

	async function refreshAgent(runnable: RunnableByPath) {
		hubFlowPreview = undefined
		try {
			const agent = await ResourceService.getResource({
				workspace: $operatingWorkspace ?? '',
				path: runnable.path
			})
			if (isStale(runnable)) return
			const config = agent.value as any
			agentInfo = {
				description: agent.description ?? undefined,
				rows: summarizeAgentBrain(config),
				tools: ((config?.tools ?? []) as AgentTool[]).map(
					(t) => t.summary || t.value?.tool_type || t.id
				),
				memoryOff: agentMemoryMode(config?.memory) === 'off'
			}
			const schema = agentRunnableSchema(config?.memory)
			if (!deepEqual(runnable.schema, schema)) runnable.schema = schema
			// Every input of a turn comes from its caller: a static one would be pinned by the
			// deployed policy, answering every viewer's message with the same one.
			if (
				Object.values(fields ?? {}).some((f) => f?.type !== 'user') ||
				!deepEqual(Object.keys(fields ?? {}).sort(), Object.keys(schema.properties).sort())
			) {
				fields = computeFields(schema, true, {})
			}
		} catch (e) {
			if (isStale(runnable)) return
			sourceFailure = sourceLoadFailure(e)
			console.error(e)
		}
	}

	let converting = $state(false)
	async function fork(path: string) {
		if (converting) return
		converting = true
		const hash = pinnedHash
		try {
			let { content, language, schema } = hash
				? await ScriptService.getScriptByHash({ workspace: $operatingWorkspace!, hash })
				: await getScriptByPath(path, $operatingWorkspace)
			if (!schema || typeof schema == 'string' || Object.keys(schema).length == 0) {
				schema = emptySchema()
				await inferArgs(language, content, schema)
			}
			if (runnable.path !== path || hash !== pinnedHash) return
			dispatch('fork', {
				type: 'inline',
				name: path,
				inlineScript: { content, language, schema, path }
			})
		} catch (e) {
			sendUserToast(`Failed to copy script: ${e}`, true)
		} finally {
			converting = false
		}
	}

	function expandSelectedStep(selection: FlowStepSelection) {
		expandedStep = selection
		expandFlow()
	}

	function expandFlow() {
		flowPath = runnable.path
		drawerShowsHubFlow = isHubFlowPath(runnable.path)
		drawerFlowViewer?.openDrawer()
	}

	function reloadPreview() {
		refreshKey++
		lastRunnable = undefined
		refresh(runnable)
	}

	function refreshSource() {
		sendUserToast('Refreshing source…')
		reloadPreview()
		viewerContext?.stateId.update((x) => x + 1)
	}

	async function openScriptEditor(path: string) {
		try {
			const script = await ScriptService.getScriptByPath({
				workspace: $operatingWorkspace!,
				path
			})
			scriptEditorDrawer?.openDrawer(script.hash, reloadPreview)
		} catch (e) {
			sendUserToast(`Failed to load script: ${e}`, true)
		}
	}

	function openScriptSettings() {
		scriptSettingsDrawer?.openDrawer(runnable.path, undefined, reloadPreview)
	}

	function setHash(hash: string | undefined) {
		if (hash) runnable.hash = hash
		else delete runnable.hash
		lastRunnable = undefined
	}

	const editItems: Item[] = $derived.by(() => {
		if (kind !== 'script' && !fromHub && $roleCaps.flows !== 'none') {
			return [
				{
					displayName: kind === 'flow' ? 'Edit shared flow' : 'Edit shared agent',
					icon: Pen,
					disabled: !!sourceFailure,
					...(kind === 'flow'
						? { action: () => openFlowEditor(runnable.path) }
						: {
								href: `/agents/edit/${runnable.path}?workspace=${$operatingWorkspace}`,
								hrefTarget: '_blank' as const
							})
				}
			]
		}
		if (hubFlowId && $roleCaps.flows === 'full') {
			return [
				{
					displayName: 'Fork to workspace',
					icon: GitFork,
					href: `/flows/add?hub=${hubFlowId}`,
					hrefTarget: '_blank'
				}
			]
		}
		return []
	})

	const sourceItems: Item[] = $derived.by(() => {
		const items: Item[] = []
		const versions = isWorkspaceScript
			? scriptHashItems({ pinnedHash, latestHash, onSetHash: setHash, onReload: reloadPreview })
			: []
		if (versions.length) items.push(...versions)
		else if (!fromHub)
			items.push({ displayName: 'Refresh source', icon: RefreshCw, action: refreshSource })
		return [
			...items,
			{
				displayName: 'Copy source path',
				icon: Copy,
				action: () => copyToClipboard(runnable.path)
			}
		]
	})

	function openFlowEditor(path: string) {
		flowEditorDrawer?.openDrawer(path, reloadPreview)
	}

	let lastRunnable: RunnableByPath | undefined = undefined
	function refresh(runnable) {
		if (deepEqual(runnable, lastRunnable)) {
			return
		}
		sourceFailure = undefined
		latestHash = undefined
		workspaceScript = undefined
		// Before the loaders: they compare against it, some before their first request.
		lastRunnable = runnable
		if (runnable.runType == 'script') {
			refreshScript(runnable)
		} else if (runnable.runType == 'flow') {
			refreshFlow(runnable)
		} else if (runnable.runType == 'agent') {
			refreshAgent(runnable)
		} else {
			hubFlowPreview = undefined
		}
	}
	$effect(() => {
		runnable.path
		runnable.hash
		untrack(() => {
			refresh(runnable)
		})
	})
</script>

{#snippet appCall()}
	{@const reference = `backend.${id}`}
	{@const call = `${reference}(${Object.keys(runnable.schema?.properties ?? {}).length ? '…' : ''})`}
	<div class="relative flex w-full min-w-0 items-center gap-2 px-2 text-2xs">
		<WorkspaceItemKindIcon kind="app" />
		<span class="flex-1 truncate text-center text-emphasis" title={call}>{call}</span>
		<CopyButton
			class="nodrag nopan pointer-events-auto"
			value={reference}
			title="Copy reference to {reference}"
		/>
	</div>
{/snippet}

<Drawer bind:this={drawerFlowViewer} size="1200px">
	<DrawerContent
		title="Flow {flowPath}"
		on:close={() => {
			flowPath = ''
			expandedStep = {}
			drawerShowsHubFlow = false
			drawerFlowViewer?.closeDrawer()
		}}
	>
		{#if drawerShowsHubFlow}
			<div class="flex flex-col flex-1 h-full min-h-0 overflow-auto">
				{#if hubFlowPreview}
					<FlowGraphViewer
						{triggerNode}
						provideTriggerContext
						fillAvailableHeight
						{...expandedStep}
						flow={{ ...hubFlowPreview, path: flowPath }}
					/>
				{:else if sourceFailure}
					{@render loadError(sourceFailure)}
				{:else}
					<div class="p-4">
						<Skeleton layout={[[40]]} />
					</div>
				{/if}
			</div>
		{:else if flowPath}
			<FlowPathViewer path={flowPath} {triggerNode} fillAvailableHeight {...expandedStep} />
		{/if}
	</DrawerContent>
</Drawer>

<ScriptEditorDrawer bind:this={scriptEditorDrawer} />
{#if canEditScript}
	<WorkspaceScriptSettingsDrawer bind:this={scriptSettingsDrawer} />
{/if}

<FlowEditorDrawer bind:this={flowEditorDrawer} on:save={reloadPreview} />

{#snippet lowCodeToolbar()}
	<div class="flex flex-row-reverse w-full gap-2">
		<AppRunButton hideShortcut {id} />

		<Button
			variant="default"
			unifiedSize="sm"
			startIcon={{ icon: RefreshCw }}
			onClick={refreshSource}
		/>
		<Button
			size="xs"
			variant="default"
			startIcon={{ icon: Trash }}
			on:click={() => {
				dispatch('delete')
			}}
		>
			Clear
		</Button>
		{#if runnable.runType == 'flow'}
			<Button variant="default" size="xs" startIcon={{ icon: Eye }} on:click={expandFlow}>
				Expand
			</Button>
			{#if hubFlowId}
				<!-- A Hub flow's steps are usually inline code, which only `flows: full` may deploy. -->
				{#if $roleCaps.flows === 'full'}
					<Button
						variant="default"
						size="xs"
						startIcon={{ icon: GitFork }}
						endIcon={{ icon: ExternalLink }}
						target="_blank"
						href="/flows/add?hub={hubFlowId}"
					>
						Fork
					</Button>
				{/if}
			{:else}
				<Button
					variant="default"
					size="xs"
					startIcon={{ icon: Pen }}
					on:click={() => {
						openFlowEditor(runnable.path)
					}}
				>
					Edit
				</Button>
				<Button
					variant="default"
					size="xs"
					startIcon={{ icon: Eye }}
					endIcon={{ icon: ExternalLink }}
					target="_blank"
					href="/flows/get/{runnable.path}?workspace={$operatingWorkspace}"
				>
					Details
				</Button>
			{/if}
		{:else if runnable.runType == 'agent'}
			<Button
				variant="default"
				unifiedSize="md"
				startIcon={{ icon: Pen }}
				endIcon={{ icon: ExternalLink }}
				target="_blank"
				href="/agents/edit/{runnable.path}?workspace={$operatingWorkspace}"
			>
				Edit
			</Button>
		{:else}
			<Button
				size="xs"
				variant="default"
				startIcon={{ icon: Pen }}
				on:click={() => {
					openScriptEditor(runnable.path)
				}}
			>
				Edit
			</Button>
			{#if $roleCaps.apps !== 'compose'}
				<Button
					size="xs"
					variant="default"
					startIcon={{ icon: GitFork }}
					on:click={() => {
						fork(runnable.path)
					}}
				>
					Fork
				</Button>
			{/if}
		{/if}
		{#if runnable.runType != 'agent'}
			<Popover
				floatingConfig={{
					middleware: [
						autoPlacement({
							allowedPlacements: [
								'bottom-start',
								'bottom-end',
								'top-start',
								'top-end',
								'top',
								'bottom'
							]
						})
					]
				}}
				closeButton
				contentClasses="block text-primary text-xs p-4 w-[20vh]"
			>
				{#snippet trigger()}
					<Button
						nonCaptureEvent={true}
						btnClasses={'bg-surface text-primay hover:bg-hover'}
						variant="default"
						size="xs"
					>
						Cache
					</Button>
				{/snippet}
				{#snippet content()}
					{#if runnable.runType == 'flow' && isHubFlowPath(runnable.path)}
						Since this is a reference to a hub flow, cache settings are managed from the flow after
						you fork it into your workspace.
					{:else}
						Since this is a reference to a workspace {runnable.runType}, set the cache in the
						{runnable.runType} settings directly by editing it. The cache will be shared by any app or
						flow that uses this {runnable.runType}.
					{/if}
				{/snippet}
			</Popover>
		{/if}

		<input
			onkeydown={stopPropagation(bubble('keydown'))}
			bind:value={runnable.name}
			placeholder="Background runnable name"
			class="!text-xs !rounded-xs"
		/>
	</div>
{/snippet}

{#if rawAppTabs}
	<div class="h-full w-full min-w-0 flex flex-col">
		<RunnableReferenceHeader
			{kind}
			path={runnable.path}
			hash={pinnedHash}
			href={sourceHref}
			onEdit={canEditScript ? () => openScriptEditor(runnable.path) : undefined}
			onSettings={canEditScript ? openScriptSettings : undefined}
			onFork={kind === 'script' && $roleCaps.apps === 'full'
				? () => fork(runnable.path)
				: undefined}
			forkDisabled={!!sourceFailure || converting || (isWorkspaceScript && !workspaceScript)}
			{editItems}
			extraItems={sourceItems}
		>
			{#snippet layout(reference, edits, actions)}
				{@render rawAppTabs?.(
					source,
					reference,
					edits,
					actions,
					scriptViewer?.getLanguage(),
					scriptTools
				)}
			{/snippet}
		</RunnableReferenceHeader>
	</div>
{:else}
	<div class="h-full flex flex-col gap-2 p-2">
		{@render lowCodeToolbar()}
		{@render source()}
	</div>
{/if}

{#snippet loadError(failure: SourceLoadFailure)}
	<SourceLoadError
		{failure}
		kind={fromHub ? `Hub ${kind}` : kind}
		path={runnable.path}
		onRetry={reloadPreview}
		onRemove={rawApps ? () => dispatch('delete') : undefined}
		onUpdate={() => setHash(latestHash)}
	/>
{/snippet}

{#snippet scriptTools()}
	{#if scriptViewer}
		<div class="ml-auto flex items-center gap-2 px-2">
			{#if workspaceScript}
				<ScriptSettingsBadges
					settings={workspaceScript}
					onclick={canEditScript && !pinnedHash ? openScriptSettings : undefined}
				/>
			{/if}
			<Button
				unifiedSize="sm"
				variant="subtle"
				onClick={() => scriptViewer?.expand()}
				startIcon={{ icon: Expand }}>Expand</Button
			>
		</div>
	{/if}
{/snippet}

{#snippet source()}
	<div
		class="w-full flex-1 min-h-0 overflow-auto {rawApps && kind === 'script'
			? 'flex flex-col p-2'
			: ''}"
	>
		{#key `${viewerContext?.stateId ? get(viewerContext.stateId) : 0}-${refreshKey}`}
			{#if sourceFailure}
				{@render loadError(sourceFailure)}
			{:else if isWorkspaceScript && !workspaceScript}
				<Skeleton layout={[[40]]} />
			{:else if rawApps && kind === 'script'}
				<FlowStepCode
					bind:this={scriptViewer}
					showHeader={false}
					collapseLockfile
					script={{ type: 'script', path: runnable.path }}
					hash={pinnedHash}
					preloadedScript={workspaceScript}
				>
					{#snippet expandedHeader()}
						<IconedPath path={runnable.path} hash={pinnedHash} />
					{/snippet}
				</FlowStepCode>
			{:else if kind === 'script'}
				<div class="border">
					<FlowModuleScript path={runnable.path} />
				</div>
			{:else if runnable.runType == 'flow'}
				{#if isHubFlowPath(runnable.path)}
					{#if hubFlowPreview}
						<div class="flex flex-col flex-1 h-full min-h-0 overflow-auto">
							<FlowGraphViewer
								{triggerNode}
								provideTriggerContext
								{...graphProps}
								flow={{ ...hubFlowPreview, path: runnable.path }}
							/>
						</div>
					{:else}
						<Skeleton layout={[[40]]} />
					{/if}
				{:else}
					<FlowPathViewer path={runnable.path} {triggerNode} {...graphProps} />
				{/if}
			{:else if runnable.runType == 'agent'}
				<div class="flex flex-col gap-2 p-2">
					{#if agentInfo?.memoryOff}
						<Alert type="info" size="xs" title="Managed memory is off">
							Each call is answered on its own inputs, so a chat would forget every turn. Pass
							<code>previous_messages</code> to give it the history.
						</Alert>
					{/if}
					{#if agentInfo?.description}
						<p class="text-xs text-secondary">{agentInfo.description}</p>
					{/if}
					<dl class="flex flex-col gap-1">
						{#each agentInfo?.rows ?? [] as row (row.label)}
							<div class="flex items-baseline gap-2 text-2xs">
								<dt class="text-tertiary shrink-0 w-28">{row.label}</dt>
								<dd class="text-secondary truncate" title={row.value}>{row.value}</dd>
							</div>
						{/each}
						{#if agentInfo?.tools.length}
							<div class="flex items-baseline gap-2 text-2xs">
								<dt class="text-tertiary shrink-0 w-28">Tools</dt>
								<dd class="flex flex-wrap gap-1">
									{#each agentInfo.tools as tool, i (i)}
										<Badge color="gray">{tool}</Badge>
									{/each}
								</dd>
							</div>
						{/if}
					</dl>
				</div>
			{:else}
				Unrecognized runType {runnable.runType}
			{/if}
		{/key}
	</div>
{/snippet}
