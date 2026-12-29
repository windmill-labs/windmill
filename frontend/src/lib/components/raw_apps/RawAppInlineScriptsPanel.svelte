<script lang="ts">
	import RawAppInlineScripRunnable, { type Runnable } from './RawAppInlineScriptRunnable.svelte'
	import { createScriptFromInlineScript } from '../apps/editor/inlineScriptsPanel/utils'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	let opWs = $derived($operatingWorkspace)

	export type RunnableTestState = { args: Record<string, any>; selectedTab: string }

	interface Props {
		runnables: Record<string, Runnable>
		selectedRunnable: string | undefined
		testState: RunnableTestState
		onEdit: (id: string) => void
		onDelete: (id: string) => void
		appPath: string
		previewOnBehalfOf?: string
	}

	let {
		runnables = $bindable(),
		selectedRunnable,
		testState = $bindable(),
		onEdit,
		onDelete,
		appPath,
		previewOnBehalfOf
	}: Props = $props()
</script>

{#if !selectedRunnable}
	<div class="text-sm text-secondary text-center py-8 px-2">
		Select a backend function in the left panel
	</div>
{:else if runnables?.[selectedRunnable]}
	{#key selectedRunnable}
		{@const id = selectedRunnable}
		<RawAppInlineScripRunnable
			{appPath}
			{id}
			{runnables}
			{previewOnBehalfOf}
			bind:args={testState.args}
			bind:selectedTab={testState.selectedTab}
			bind:runnable={runnables[id]}
			onEdit={() => onEdit(id)}
			on:delete={() => onDelete(id)}
			on:createScriptFromInlineScript={(e) => {
				createScriptFromInlineScript(id, e.detail, opWs ?? '', appPath)
			}}
		/>{/key}
{:else}
	<div class="text-sm text-primary text-center py-8 px-2">
		No backend function named {selectedRunnable}
	</div>
{/if}
