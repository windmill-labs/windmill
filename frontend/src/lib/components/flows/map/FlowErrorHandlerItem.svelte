<script lang="ts">
	import type { FlowEditorContext } from '../types'
	import { refreshStateStore } from '$lib/svelte5Utils.svelte'
	import { createEventDispatcher, getContext } from 'svelte'
	import { CircleAlert, X } from 'lucide-svelte'
	import { push } from '$lib/history.svelte'
	import InsertModulePopover from '$lib/components/flows/map/InsertModulePopover.svelte'
	import InsertModuleInner from './InsertModuleInner.svelte'
	import { insertNewFailureModule } from '$lib/components/flows/flowStateUtils.svelte'
	import type { RawScript, ScriptLang } from '$lib/gen'
	import Button from '$lib/components/common/button/Button.svelte'

	let {
		disableAi,
		small,
		inline = false,
		compact = false
	}: {
		small: boolean
		inline?: boolean
		disableAi?: boolean
		compact?: boolean
	} = $props()

	const dispatch = createEventDispatcher<{
		generateStep: { moduleId: string; instructions: string; lang: ScriptLang }
	}>()

	const editor = getContext<FlowEditorContext>('FlowEditorContext')
	const { selectionManager, flowStore, opWorkspace, history } = editor

	async function insertFailureModule(
		inlineScript?: {
			language: RawScript['language']
			subkind: 'pgsql' | 'flow'
			instructions?: string
		},
		wsScript?: { path: string; summary: string; hash: string | undefined }
	) {
		if (!(await insertNewFailureModule(editor, inlineScript, wsScript, opWorkspace?.()))) return

		if (inlineScript?.instructions) {
			dispatch('generateStep', {
				moduleId: 'failure',
				instructions: inlineScript.instructions,
				lang: inlineScript.language
			})
		}

		selectionManager.selectId('failure', { openPanel: true })
		refreshStateStore(flowStore)
	}

	function deleteFailureModule() {
		push(history, flowStore.val)
		flowStore.val.value.failure_module = undefined
		selectionManager.clearSelection()
	}

	const summary = $derived(flowStore.val.value.failure_module?.summary || 'Error handler')
</script>

{#if flowStore.val?.value?.failure_module}
	<div class="relative flex items-center group/handler">
		<Button
			variant="subtle"
			unifiedSize="sm"
			id="flow-editor-error-handler"
			title={small && flowStore.val.value.failure_module?.summary
				? `Error handler: ${summary}`
				: `Edit ${summary}`}
			aria-label="Edit error handler"
			selected={selectionManager.getSelectedId() === 'failure'}
			startIcon={{ icon: CircleAlert }}
			iconOnly={compact}
			onClick={() => selectionManager.selectId('failure')}
		>
			<!-- The small chip names its role, which a handler's own name does not say; the name is in
			     its tooltip. -->
			{#if !compact}<span class={small ? 'truncate' : 'max-w-32 truncate'}
					>{small ? 'Error handler' : summary}</span
				>{/if}
		</Button>
		<Button
			title="Remove error handler"
			aria-label="Remove error handler"
			unifiedSize="2xs"
			variant="default"
			wrapperClasses="absolute -top-2 -right-2 opacity-0 group-hover/handler:opacity-100 group-focus-within/handler:opacity-100 [@media(hover:none)]:opacity-100"
			iconOnly
			startIcon={{ icon: X }}
			onClick={deleteFailureModule}
		/>
	</div>
{:else if inline}
	<InsertModuleInner
		kind="failure"
		{disableAi}
		on:new={(e) => insertFailureModule(e.detail.inlineScript)}
		on:pickScript={(e) => insertFailureModule(undefined, e.detail)}
	/>
{:else}
	<InsertModulePopover
		{disableAi}
		placement={'bottom'}
		on:new={(e) => {
			insertFailureModule(e.detail.inlineScript)
		}}
		on:pickScript={(e) => {
			insertFailureModule(undefined, e.detail)
		}}
		kind="failure"
	>
		{#snippet trigger()}
			<span
				class="flex h-7 items-center justify-center gap-2 rounded-md text-xs font-normal text-primary hover:bg-surface-hover {compact
					? 'w-7'
					: 'px-3'}"
				title="Add an error handler"
				id="flow-editor-add-step-error-handler-button"
			>
				<CircleAlert size={14} />
				{#if !compact}Error handler{/if}
			</span>
		{/snippet}
	</InsertModulePopover>
{/if}
