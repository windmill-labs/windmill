<script lang="ts">
	import RawAppInlineScripRunnable, { type Runnable } from './RawAppInlineScriptRunnable.svelte'
	import { createScriptFromInlineScript } from '../apps/editor/inlineScriptsPanel/utils'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	let opWs = $derived($operatingWorkspace)

	interface Props {
		runnables: Record<string, Runnable>
		selectedRunnable: string | undefined
		appPath: string
		previewOnBehalfOf?: string
	}

	let {
		runnables = $bindable(),
		selectedRunnable = $bindable(),
		appPath,
		previewOnBehalfOf
	}: Props = $props()
</script>

{#if !selectedRunnable}
	<div class="text-sm text-secondary text-center py-8 px-2">
		Select a runnable on the left panel
	</div>
{:else if runnables?.[selectedRunnable]}
	{#key selectedRunnable}
		<RawAppInlineScripRunnable
			{appPath}
			{runnables}
			{previewOnBehalfOf}
			on:createScriptFromInlineScript={(e) => {
				createScriptFromInlineScript(selectedRunnable ?? '', e.detail, opWs ?? '', appPath)
			}}
			on:delete={() => {
				if (selectedRunnable) {
					delete runnables[selectedRunnable]
				}
				selectedRunnable = undefined
			}}
			id={selectedRunnable}
			bind:runnable={runnables[selectedRunnable]}
		/>{/key}
{:else}
	<div class="text-sm text-primary text-center py-8 px-2">
		No runnable at id {selectedRunnable}
	</div>
{/if}
