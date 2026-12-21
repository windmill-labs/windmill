<script lang="ts">
	import { Button, Drawer, DrawerContent, Tab, Tabs } from '$lib/components/common'
	import PickHubScript from '$lib/components/flows/pickers/PickHubScript.svelte'
	import PickHubFlow from '$lib/components/flows/pickers/PickHubFlow.svelte'
	import { Bot, Building, Globe2, MousePointer, Plus } from 'lucide-svelte'
	import InlineScriptList from './InlineScriptList.svelte'
	import type {
		InlineScript,
		PathRunType,
		Runnable,
		StaticAppInput
	} from '$lib/components/apps/inputType'
	import WorkspaceScriptList from './WorkspaceScriptList.svelte'
	import WorkspaceFlowList from './WorkspaceFlowList.svelte'
	import WorkspaceAgentList from './WorkspaceAgentList.svelte'
	import { createEventDispatcher, onDestroy, untrack, type Snippet } from 'svelte'
	import { getScriptByPath } from '$lib/scripts'
	import { sendUserToast } from '$lib/toast'
	import { emptySchema } from '$lib/utils'
	import { loadSchema } from '$lib/infer'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { useHubPicks } from '$lib/hubPicks'

	const operatingWorkspace = useOperatingWorkspace()
	const roleCaps = useRoleCapabilities()
	const hubPicks = useHubPicks()
	import { buildPathRunnableSelection } from './runnableSelectorUtils'

	type TabType =
		| 'hubscripts'
		| 'hubflows'
		| 'workspacescripts'
		| 'workspaceflows'
		| 'workspaceagents'
		| 'inlinescripts'

	interface Props {
		trigger?: Snippet<
			[
				open: (tab: TabType | 'fork') => void,
				pickPath: (path: string, runType: PathRunType) => Promise<void>,
				loading: boolean,
				cancelPick: () => void
			]
		>
		defaultUserInput?: boolean
		hideCreateScript?: boolean
		onlyFlow?: boolean
		rawApps?: boolean
		unusedInlineScripts: { name: string; inlineScript: InlineScript }[]
	}

	let {
		trigger,
		defaultUserInput = false,
		hideCreateScript = false,
		onlyFlow = false,
		rawApps = false,
		unusedInlineScripts = $bindable()
	}: Props = $props()

	let forking = $state(false)
	let pending = $state<symbol>()
	function cancelPick() {
		pending = undefined
	}
	onDestroy(cancelPick)

	let tab: TabType = $state(
		untrack(() => onlyFlow)
			? 'workspaceflows'
			: unusedInlineScripts?.length > 0
				? 'inlinescripts'
				: 'workspacescripts'
	)
	let filter: string = $state('')
	let picker: Drawer | undefined = $state()
	const selectLabel = $derived(
		onlyFlow
			? 'Select a flow'
			: rawApps
				? 'Select a script, flow or agent'
				: 'Select a script or flow'
	)

	const dispatch = createEventDispatcher<{
		pick: {
			runnable: Runnable
			fields: Record<string, StaticAppInput>
		}
	}>()

	function openDrawer(source: TabType | 'fork') {
		forking = source === 'fork'
		tab = source === 'fork' ? 'workspacescripts' : source
		filter = ''
		picker?.openDrawer()
	}

	async function loadSelection(
		workspace: string,
		path: string,
		runType: PathRunType,
		fork: boolean
	) {
		if (fork) {
			const { content, language } = await getScriptByPath(path, workspace)
			return {
				runnable: { type: 'inline' as const, name: path, inlineScript: { content, language } },
				fields: {}
			}
		}

		const loaded = await loadSchema(workspace, path, runType)
		loaded.schema ??= emptySchema()
		loaded.schema.order ??= Object.keys(loaded.schema.properties ?? {})
		return buildPathRunnableSelection(path, runType, loaded, defaultUserInput, rawApps)
	}

	async function pickPath(path: string, runType: PathRunType, fork = false) {
		const workspace = $operatingWorkspace
		if (pending || !workspace || (fork && $roleCaps.apps !== 'full')) return
		const request = Symbol()
		pending = request
		try {
			const selection = await loadSelection(workspace, path, runType, fork)
			if (pending !== request || workspace !== $operatingWorkspace) return
			dispatch('pick', selection)
			picker?.closeDrawer()
		} catch (error) {
			if (pending === request) sendUserToast(`Could not load ${path}: ${error}`, true)
		} finally {
			if (pending === request) cancelPick()
		}
	}

	function pickInlineScript(name: string) {
		const unusedInlineScriptIndex = unusedInlineScripts?.findIndex((script) => script.name === name)
		const unusedInlineScript = unusedInlineScripts?.[unusedInlineScriptIndex]
		dispatch('pick', {
			runnable: {
				type: 'inline',
				name,
				inlineScript: unusedInlineScript.inlineScript
			},
			fields: {}
		})

		unusedInlineScripts.splice(unusedInlineScriptIndex, 1)
		unusedInlineScripts = unusedInlineScripts
	}

	function createScript() {
		let newScriptName = `Inline Script`

		dispatch('pick', {
			runnable: {
				type: 'inline',
				name: newScriptName,
				inlineScript: undefined
			},
			fields: {}
		})
	}
</script>

<Drawer bind:this={picker} size="1000px" on:close={cancelPick}>
	<DrawerContent title={forking ? 'Fork a script' : selectLabel} on:close={picker.closeDrawer}>
		<div>
			<div class="max-w-6xl">
				<Tabs bind:selected={tab}>
					{#if !onlyFlow}
						{#if !rawApps}
							<Tab value="inlinescripts" label="Detached inline scripts" icon={Building} />
						{/if}
						<Tab value="workspacescripts" label="Workspace scripts" icon={Building} />
					{/if}
					{#if !forking}
						<Tab value="workspaceflows" label="Workspace flows" icon={Building} />
					{/if}
					{#if rawApps && !onlyFlow && !forking}
						<Tab value="workspaceagents" label="AI agents" icon={Bot} />
					{/if}
					{#if $hubPicks.hub && !onlyFlow}
						<Tab value="hubscripts" label="Hub scripts" icon={Globe2} />
					{/if}
					{#if $roleCaps.code && !forking}
						<Tab value="hubflows" label="Hub flows" icon={Globe2} />
					{/if}
				</Tabs>
				<div class="my-2"></div>
				<div class="flex flex-col gap-y-16">
					<div class="flex flex-col">
						{#if tab == 'inlinescripts'}
							<InlineScriptList
								on:pick={(e) => pickInlineScript(e.detail)}
								inlineScripts={unusedInlineScripts
									? unusedInlineScripts.map((uis) => uis.name)
									: []}
							/>
						{:else if tab == 'workspacescripts'}
							<WorkspaceScriptList on:pick={(e) => pickPath(e.detail, 'script', forking)} />
						{:else if tab == 'workspaceflows'}
							<WorkspaceFlowList on:pick={(e) => pickPath(e.detail, 'flow')} />
						{:else if tab == 'workspaceagents'}
							<WorkspaceAgentList on:pick={(e) => pickPath(e.detail, 'agent')} />
						{:else if tab == 'hubscripts'}
							<PickHubScript
								bind:filter
								on:pick={(e) => pickPath(e.detail.path, 'hubscript', forking)}
							/>
						{:else if tab == 'hubflows'}
							<PickHubFlow
								bind:filter
								on:pick={(e) => pickPath(`hub/flows/${e.detail.flow_id}`, 'flow')}
							/>
						{/if}
					</div>
				</div>
			</div>
		</div>
	</DrawerContent>
</Drawer>

{#if trigger}
	{@render trigger(openDrawer, pickPath, !!pending, cancelPick)}
{:else}
	<div class="flex flex-col gap-2">
		{#if !hideCreateScript}
			<Button
				on:click={createScript}
				unifiedSize="md"
				variant="default"
				startIcon={{ icon: Plus }}
				btnClasses="truncate w-full"
				id="app-editor-create-inline-script"
			>
				Create an inline script
			</Button>
		{/if}
		<Button
			on:click={() => picker?.openDrawer()}
			unifiedSize="md"
			variant={rawApps ? 'contained' : 'border'}
			startIcon={{ icon: MousePointer }}
			btnClasses="truncate w-full"
		>
			{selectLabel}
		</Button>
	</div>
{/if}
