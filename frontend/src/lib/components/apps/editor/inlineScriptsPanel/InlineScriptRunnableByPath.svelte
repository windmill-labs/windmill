<script lang="ts">
	import { createBubbler, stopPropagation } from 'svelte/legacy'

	const bubble = createBubbler()
	import { Alert, Button, Drawer, DrawerContent } from '$lib/components/common'
	import FlowGraphViewer from '$lib/components/FlowGraphViewer.svelte'
	import Skeleton from '$lib/components/common/skeleton/Skeleton.svelte'
	import FlowModuleScript from '$lib/components/flows/content/FlowModuleScript.svelte'
	import FlowPathViewer from '$lib/components/flows/content/FlowPathViewer.svelte'
	import {
		emptySchema,
		getHubFlowIdFromPath,
		isHubFlowPath,
		sendUserToast,
		type Item
	} from '$lib/utils'
	import { getContext, tick, untrack } from 'svelte'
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
	import { inferArgs, loadSchema } from '$lib/infer'
	import AppRunButton from './AppRunButton.svelte'
	import { getScriptByPath } from '$lib/scripts'
	import { autoPlacement } from '@floating-ui/core'
	import { ExternalLink, Eye, GitFork, Pen, RefreshCw, TextCursorInput, Trash } from 'lucide-svelte'
	import { get } from 'svelte/store'
	import RunButton from '$lib/components/RunButton.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import ScriptEditorDrawer from '$lib/components/flows/content/ScriptEditorDrawer.svelte'
	import FlowEditorDrawer from '$lib/components/flows/content/FlowEditorDrawer.svelte'
	import { FlowService, ResourceService, ScriptService, type OpenFlow } from '$lib/gen'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import IconedPath from '$lib/components/IconedPath.svelte'
	import { scriptHashItems } from '$lib/components/flows/common/scriptHashItems'
	import { summarizeAgentBrain, type AgentTool } from '$lib/components/flows/agentResourceUtils'
	import { agentRunnableSchema } from '$lib/components/raw_apps/agentRunnable'
	import { agentMemoryMode } from '$lib/components/flows/agentFormFields'
	import { replaceScriptPlaceholderWithItsValues } from '$lib/hub'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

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
		rawApps?: boolean
		isLoading?: boolean
		onRun?: any
		onCancel?: any
		hubFlowPreview?: OpenFlow | undefined
	}

	let {
		runnable = $bindable(),
		fields = $bindable(),
		id,
		rawApps = false,
		isLoading = false,
		onRun = async () => {},
		onCancel = async () => {},
		hubFlowPreview = $bindable(undefined)
	}: Props = $props()

	const viewerContext = getContext<AppViewerContext>('AppViewerContext')

	let drawerFlowViewer: Drawer | undefined = $state(undefined)
	let flowPath: string = $state('')
	let drawerShowsHubFlow = $state(false)
	let notFound = $state(false)
	let hubFlowId = $derived(getHubFlowIdFromPath(runnable.path))

	// Key to force re-mounting of viewer components (bypasses FlowModuleScript cache)
	let refreshKey = $state(0)

	let scriptEditorDrawer: ScriptEditorDrawer | undefined = $state(undefined)
	let flowEditorDrawer: FlowEditorDrawer | undefined = $state(undefined)

	const dispatch = createEventDispatcher()

	// Raw apps only: a low-code app's policy has no place for the pin.
	let pinnable = $derived(
		rawApps && runnable.runType == 'script' && !runnable.path.startsWith('hub/')
	)
	let latestHash: string | undefined = $state(undefined)

	function setHash(hash: string | undefined) {
		if (hash) {
			runnable.hash = hash
		} else {
			delete runnable.hash
		}
		lastRunnable = undefined
	}

	function reload() {
		refreshKey++
		lastRunnable = undefined
		refresh(runnable)
	}

	function expandFlow() {
		flowPath = runnable.path
		drawerShowsHubFlow = isHubFlowPath(runnable.path)
		drawerFlowViewer?.openDrawer()
	}

	let editingName = $state(false)

	// Raw apps: every action on the runnable but Run sits in one menu, as for a flow step, since
	// the panel is too narrow for a row of buttons.
	const rawAppItems: Item[] = $derived.by(() => {
		const { path, runType } = runnable
		const items: Item[] = []
		const cacheHint = `Its cache is set in the ${runType}'s own settings and shared by every app and flow that uses it`
		if (runType === 'flow') {
			items.push({ displayName: 'Expand', icon: Eye, action: expandFlow })
			if (hubFlowId) {
				// A Hub flow's steps are usually inline code, which only `flows: full` may deploy.
				if ($roleCaps.flows === 'full') {
					items.push({
						displayName: 'Fork',
						icon: GitFork,
						tooltip: 'Cache settings are managed from the flow once forked into your workspace',
						href: `/flows/add?hub=${hubFlowId}`,
						hrefTarget: '_blank'
					})
				}
			} else {
				items.push(
					{
						displayName: 'Edit the flow',
						icon: Pen,
						tooltip: cacheHint,
						action: () => openFlowEditor(path)
					},
					{
						displayName: 'Details',
						icon: ExternalLink,
						href: `/flows/get/${path}?workspace=${$operatingWorkspace}`,
						hrefTarget: '_blank'
					}
				)
			}
		} else if (runType === 'agent') {
			items.push({
				displayName: 'Edit the agent',
				icon: Pen,
				href: `/agents/edit/${path}?workspace=${$operatingWorkspace}`,
				hrefTarget: '_blank'
			})
		} else {
			if (pinnable) {
				items.push({
					displayName: "Edit the script's code",
					icon: Pen,
					disabled: runnable.hash != undefined,
					tooltip: runnable.hash != undefined ? 'Unlock the hash to edit' : cacheHint,
					action: () => openScriptEditor(path)
				})
			}
			if ($roleCaps.apps !== 'compose') {
				items.push({
					displayName: 'Fork into an inline script',
					icon: GitFork,
					action: () => fork(path)
				})
			}
		}
		items.push({
			displayName: 'Edit name',
			icon: TextCursorInput,
			action: () => (editingName = true)
		})
		const versionItems = pinnable
			? scriptHashItems({
					pinnedHash: runnable.hash,
					latestHash,
					onSetHash: setHash,
					onReload: reload
				})
			: []
		// A Hub path names one version, so there is no later one to load.
		if (versionItems.length === 0 && !path.startsWith('hub/')) {
			versionItems.push({
				displayName: runType === 'script' ? 'Reload latest hash' : 'Reload latest version',
				icon: RefreshCw,
				action: reload
			})
		}
		if (versionItems.length > 0) {
			versionItems[0].separatorTop = true
		}
		items.push(...versionItems, {
			displayName: 'Delete',
			icon: Trash,
			type: 'delete',
			separatorTop: true,
			action: () => dispatch('delete')
		})
		return items
	})

	async function refreshScript(runnable: RunnableByPath) {
		hubFlowPreview = undefined
		try {
			const latest = await getScriptByPath(runnable.path, $operatingWorkspace)
			latestHash = latest.hash
			const loaded = runnable.hash
				? await ScriptService.getScriptByHash({
						workspace: $operatingWorkspace!,
						hash: runnable.hash
					})
				: latest
			const schema = loaded.schema ?? emptySchema()
			if (!deepEqual(runnable.schema, schema)) {
				runnable.schema = schema
				if (!runnable.schema.order) {
					runnable.schema.order = Object.keys(runnable.schema.properties ?? {})
				}
				fields = computeFields(schema, false, fields ?? {})
			}
		} catch (e) {
			notFound = true
			console.error(e)
		}
	}

	async function refreshFlow(runnable: RunnableByPath) {
		hubFlowPreview = undefined
		try {
			const hubFlowId = getHubFlowIdFromPath(runnable.path)
			if (hubFlowId !== undefined) {
				const hub = await FlowService.getHubFlowById({ id: hubFlowId })
				const flow = hub.flow ? structuredClone(hub.flow) : undefined
				if (flow?.value.preprocessor_module?.value.type === 'rawscript') {
					flow.value.preprocessor_module.value.content = replaceScriptPlaceholderWithItsValues(
						String(hubFlowId),
						flow.value.preprocessor_module.value.content
					)
				}

				if (!flow) {
					notFound = true
					return
				}

				hubFlowPreview = flow
				const schema =
					flow.schema && typeof flow.schema === 'object' && Object.keys(flow.schema).length > 0
						? (flow.schema as any)
						: emptySchema()
				if (!deepEqual(runnable.schema, schema)) {
					runnable.schema = schema
					if (!runnable.schema.order) {
						runnable.schema.order = Object.keys(runnable.schema.properties ?? {})
					}
					fields = computeFields(schema, false, fields ?? {})
				}
				return
			}

			const loaded = await loadSchema($operatingWorkspace ?? '', runnable.path, 'flow')
			const schema = loaded?.schema ?? emptySchema()
			if (!deepEqual(runnable.schema, schema)) {
				runnable.schema = schema
				if (!runnable.schema.order) {
					runnable.schema.order = Object.keys(runnable.schema.properties ?? {})
				}
				fields = computeFields(schema, false, fields ?? {})
			}
		} catch (e) {
			notFound = true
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
			notFound = true
			console.error(e)
		}
	}

	async function fork(path: string) {
		let { content, language, schema } = runnable.hash
			? await ScriptService.getScriptByHash({
					workspace: $operatingWorkspace!,
					hash: runnable.hash
				})
			: await getScriptByPath(path)
		if (!schema || typeof schema == 'string' || Object.keys(schema).length == 0) {
			schema = emptySchema()
			await inferArgs(language, content, schema)
		}
		dispatch('fork', {
			type: 'inline',
			name: path,
			inlineScript: {
				content,
				language,
				schema,
				path
			}
		})
	}

	async function openScriptEditor(path: string) {
		try {
			const script = await ScriptService.getScriptByPath({
				workspace: $operatingWorkspace!,
				path
			})
			scriptEditorDrawer?.openDrawer(script.hash, () => {
				// Increment refreshKey to force re-mounting of FlowModuleScript (bypasses cache)
				refreshKey++
				// Refresh the schema
				lastRunnable = undefined
				refresh(runnable)
			})
		} catch (e) {
			sendUserToast(`Failed to load script: ${e}`, true)
		}
	}

	function openFlowEditor(path: string) {
		flowEditorDrawer?.openDrawer(path, () => {
			// Increment refreshKey to force re-mounting of FlowPathViewer (bypasses cache)
			refreshKey++
			// Refresh the schema
			lastRunnable = undefined
			refresh(runnable)
		})
	}

	let lastRunnable: RunnableByPath | undefined = undefined
	function refresh(runnable) {
		if (deepEqual(runnable, lastRunnable)) {
			return
		}
		notFound = false
		if (runnable.runType == 'script') {
			refreshScript(runnable)
		} else if (runnable.runType == 'flow') {
			refreshFlow(runnable)
		} else if (runnable.runType == 'agent') {
			refreshAgent(runnable)
		} else {
			hubFlowPreview = undefined
		}
		lastRunnable = runnable
	}
	$effect(() => {
		runnable.path
		runnable.hash
		untrack(() => {
			refresh(runnable)
		})
	})
</script>

<Drawer bind:this={drawerFlowViewer} size="1200px">
	<DrawerContent
		title="Flow {flowPath}"
		on:close={() => {
			flowPath = ''
			drawerShowsHubFlow = false
			drawerFlowViewer?.closeDrawer()
		}}
	>
		{#if drawerShowsHubFlow}
			<div class="flex flex-col flex-1 h-full min-h-0 overflow-auto">
				{#if hubFlowPreview}
					<FlowGraphViewer
						triggerNode
						provideTriggerContext
						fillAvailableHeight
						flow={{ ...hubFlowPreview, path: flowPath }}
					/>
				{:else if notFound}
					<div class="p-4 text-red-400">Hub flow not found at {flowPath}</div>
				{:else}
					<div class="p-4">
						<Skeleton layout={[[40]]} />
					</div>
				{/if}
			</div>
		{:else if flowPath}
			<FlowPathViewer path={flowPath} fillAvailableHeight />
		{/if}
	</DrawerContent>
</Drawer>

<ScriptEditorDrawer
	bind:this={scriptEditorDrawer}
	on:save={() => {
		// Increment refreshKey to force re-mounting of FlowModuleScript (bypasses cache)
		refreshKey++
		// Refresh the schema
		lastRunnable = undefined
		refresh(runnable)
	}}
/>

<FlowEditorDrawer
	bind:this={flowEditorDrawer}
	on:save={() => {
		// Increment refreshKey to force re-mounting of FlowPathViewer (bypasses cache)
		refreshKey++
		// Refresh the schema
		lastRunnable = undefined
		refresh(runnable)
	}}
/>

<div class="p-2 h-full flex flex-col gap-2">
	{#if rawApps}
		<div class="flex items-center w-full gap-2">
			{#if editingName}
				<TextInput
					bind:value={runnable.name}
					size="sm"
					inputProps={{
						placeholder: 'Runnable name',
						autofocus: true,
						onblur: () => (editingName = false),
						onkeydown: (e) => {
							e.stopPropagation()
							if (e.key === 'Enter' || e.key === 'Escape') editingName = false
						}
					}}
				/>
			{:else}
				<div class="min-w-0" title={runnable.path}>
					<IconedPath path={runnable.path} hash={runnable.hash} />
				</div>
				<DropdownV2 size="sm" placement="bottom-end" items={rawAppItems} />
			{/if}
			<div class="ml-auto shrink-0">
				<RunButton hideShortcut {isLoading} {onRun} {onCancel} />
			</div>
		</div>
	{:else}
		<div class="flex flex-row-reverse w-full gap-2">
			<AppRunButton hideShortcut {id} />

			<Button
				variant="default"
				size="xs"
				startIcon={{ icon: RefreshCw }}
				on:click={async () => {
					sendUserToast('Getting latest runnable version at that path')
					// Increment refreshKey to force re-mounting of viewer components (bypasses cache)
					refreshKey++
					lastRunnable = undefined
					refresh(runnable)
					if (viewerContext) {
						viewerContext.stateId.update((x) => x + 1)
					}
					await tick()
				}}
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
							Since this is a reference to a hub flow, cache settings are managed from the flow
							after you fork it into your workspace.
						{:else}
							Since this is a reference to a workspace {runnable.runType}, set the cache in the
							{runnable.runType} settings directly by editing it. The cache will be shared by any app
							or flow that uses this {runnable.runType}.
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
	{/if}
	<div class="w-full grow min-h-0 overflow-y-auto">
		{#key `${viewerContext?.stateId ? get(viewerContext.stateId) : 0}-${refreshKey}`}
			{#if notFound}
				<div class="text-red-400">
					{#if runnable.runType == 'flow' && isHubFlowPath(runnable.path)}
						Hub flow not found at {runnable.path}
					{:else}
						{runnable.runType} not found at {runnable.path} in workspace {$operatingWorkspace}
					{/if}
				</div>
			{:else if runnable.runType == 'script' || runnable.runType == 'hubscript'}
				<div class="border">
					<FlowModuleScript path={runnable.path} hash={runnable.hash} />
				</div>
			{:else if runnable.runType == 'flow'}
				{#if isHubFlowPath(runnable.path)}
					{#if hubFlowPreview}
						<div class="flex flex-col flex-1 h-full min-h-0 overflow-auto">
							<FlowGraphViewer
								triggerNode
								provideTriggerContext
								fillAvailableHeight
								flow={{ ...hubFlowPreview, path: runnable.path }}
							/>
						</div>
					{:else}
						<Skeleton layout={[[40]]} />
					{/if}
				{:else}
					<FlowPathViewer path={runnable.path} fillAvailableHeight />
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
</div>
