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
	import { createEventDispatcher, untrack } from 'svelte'
	import type { Schema } from '$lib/common'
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
		defaultUserInput?: boolean
		hideCreateScript?: boolean
		onlyFlow?: boolean
		rawApps?: boolean
		unusedInlineScripts: { name: string; inlineScript: InlineScript }[]
	}

	let {
		defaultUserInput = false,
		hideCreateScript = false,
		onlyFlow = false,
		rawApps = false,
		unusedInlineScripts = $bindable()
	}: Props = $props()

	// const { app, workspace } = getContext<AppViewerContext>('AppViewerContext')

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

	async function loadSchemaFromTriggerable(
		path: string,
		runType: PathRunType
	): Promise<{ schema: Schema; summary: string | undefined }> {
		const schema = await loadSchema($operatingWorkspace!, path, runType)
		if (!schema.schema.order) {
			schema.schema.order = Object.keys(schema.schema.properties ?? {})
		}
		return schema ?? { schema: emptySchema(), summary: undefined }
	}

	async function pickScript(path: string) {
		const selection = buildPathRunnableSelection(
			path,
			'script',
			await loadSchemaFromTriggerable(path, 'script'),
			defaultUserInput,
			rawApps
		)
		dispatch('pick', {
			runnable: selection.runnable,
			fields: selection.fields
		})
	}

	async function pickFlow(path: string) {
		const selection = buildPathRunnableSelection(
			path,
			'flow',
			await loadSchemaFromTriggerable(path, 'flow'),
			defaultUserInput,
			rawApps
		)
		dispatch('pick', {
			runnable: selection.runnable,
			fields: selection.fields
		})
	}

	async function pickAgent(path: string) {
		const selection = buildPathRunnableSelection(
			path,
			'agent',
			await loadSchemaFromTriggerable(path, 'agent'),
			defaultUserInput,
			rawApps
		)
		dispatch('pick', {
			runnable: selection.runnable,
			fields: selection.fields
		})
	}

	async function pickHubScript(path: string) {
		const selection = buildPathRunnableSelection(
			path,
			'hubscript',
			await loadSchemaFromTriggerable(path, 'hubscript'),
			defaultUserInput,
			rawApps
		)
		dispatch('pick', {
			runnable: selection.runnable,
			fields: selection.fields
		})
	}

	async function pickHubFlow(item: { flow_id: number }) {
		const path = `hub/flows/${item.flow_id}`
		const selection = buildPathRunnableSelection(
			path,
			'flow',
			await loadSchemaFromTriggerable(path, 'flow'),
			defaultUserInput,
			rawApps
		)
		dispatch('pick', {
			runnable: selection.runnable,
			fields: selection.fields
		})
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

<Drawer bind:this={picker} size="1000px">
	<DrawerContent title={selectLabel} on:close={picker.closeDrawer}>
		<div>
			<div class="max-w-6xl">
				<Tabs bind:selected={tab}>
					{#if !onlyFlow}
						{#if !rawApps}
							<Tab value="inlinescripts" label="Detached inline scripts" icon={Building} />
						{/if}
						<Tab value="workspacescripts" label="Workspace scripts" icon={Building} />
					{/if}
					<Tab value="workspaceflows" label="Workspace flows" icon={Building} />
					{#if rawApps && !onlyFlow}
						<Tab value="workspaceagents" label="AI agents" icon={Bot} />
					{/if}
					{#if $hubPicks.hub && !onlyFlow}
						<Tab value="hubscripts" label="Hub scripts" icon={Globe2} />
					{/if}
					{#if $roleCaps.code}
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
							<WorkspaceScriptList on:pick={(e) => pickScript(e.detail)} />
						{:else if tab == 'workspaceflows'}
							<WorkspaceFlowList on:pick={(e) => pickFlow(e.detail)} />
						{:else if tab == 'workspaceagents'}
							<WorkspaceAgentList on:pick={(e) => pickAgent(e.detail)} />
						{:else if tab == 'hubscripts'}
							<PickHubScript bind:filter on:pick={(e) => pickHubScript(e.detail.path)} />
						{:else if tab == 'hubflows'}
							<PickHubFlow bind:filter on:pick={(e) => pickHubFlow(e.detail)} />
						{/if}
					</div>
				</div>
			</div>
		</div>
	</DrawerContent>
</Drawer>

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
