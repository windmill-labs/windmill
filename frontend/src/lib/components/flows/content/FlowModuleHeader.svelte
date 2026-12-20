<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import { type FlowModule } from '$lib/gen'
	import { useRoleCapabilities } from '$lib/operatorWriteRights'
	import { createEventDispatcher, getContext } from 'svelte'
	import { Pen, RefreshCcw, Save } from 'lucide-svelte'
	import type { FlowEditorContext } from '../types'
	import { sendUserToast } from '$lib/utils'
	import type { FlowBuilderWhitelabelCustomUi } from '$lib/components/custom_ui'

	interface Props {
		module: FlowModule
	}

	let { module }: Props = $props()
	const { flowEditorDrawer } = getContext<FlowEditorContext>('FlowEditorContext')
	const roleCaps = useRoleCapabilities()

	const dispatch = createEventDispatcher()
	let customUi: undefined | FlowBuilderWhitelabelCustomUi = getContext('customUi')
</script>

<div class="flex shrink-0 flex-row items-center gap-2 whitespace-nowrap">
	{#if module.value.type === 'flow'}
		<Button
			unifiedSize="sm"
			variant="subtle"
			on:click={async () => {
				if (module.value.type == 'flow') {
					$flowEditorDrawer?.openDrawer(module.value.path, () => {
						dispatch('reload')
						sendUserToast('Flow has been updated')
					})
				}
			}}
			startIcon={{ icon: Pen }}
			iconOnly={false}
		>
			Edit
		</Button>
		<Button
			unifiedSize="sm"
			variant="subtle"
			on:click={async () => {
				dispatch('reload')
			}}
			title="Reload flow"
			startIcon={{
				icon: RefreshCcw
			}}
			iconOnly={true}
		/>
	{/if}

	{#if module.value.type === 'rawscript' && $roleCaps.code}
		{#if customUi?.saveToWorkspace != false && customUi?.editorBar?.saveToWorkspace != false}
			<Button
				unifiedSize="sm"
				variant="subtle"
				startIcon={{ icon: Save }}
				on:click={() => dispatch('createScriptFromInlineScript')}
				iconOnly={true}
				title="Save to workspace"
			/>
		{/if}
	{/if}
</div>
