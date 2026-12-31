<script lang="ts">
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import type { FlowEditorContext } from '../types'
	import { refreshStateStore } from '$lib/svelte5Utils.svelte'
	import { createEventDispatcher, getContext } from 'svelte'
	import { Bug, Pencil, X } from 'lucide-svelte'
	import InsertModulePopover from '$lib/components/flows/map/InsertModulePopover.svelte'
	import { insertNewFailureModule } from '$lib/components/flows/flowStateUtils.svelte'
	import type { RawScript, ScriptLang } from '$lib/gen'
	import { twMerge } from 'tailwind-merge'
	import Button from '$lib/components/common/button/Button.svelte'
	import { draftableScriptPath, getLinkedDraftsContext } from '../linkedDrafts.svelte'

	let {
		disableAi,
		small,
		compact = false
	}: {
		small: boolean
		disableAi?: boolean
		compact?: boolean
	} = $props()

	const dispatch = createEventDispatcher<{
		generateStep: { moduleId: string; instructions: string; lang: ScriptLang }
	}>()

	const editor = getContext<FlowEditorContext>('FlowEditorContext')
	const { selectionManager, flowStore, opWorkspace } = editor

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

		selectionManager.selectId('failure')
		refreshStateStore(flowStore)
	}

	function deleteFailureModule() {
		flowStore.val.value.failure_module = undefined
		// The panel has to land somewhere once the error handler is gone, but that is a
		// consequence of the delete — not a request to see the flow's settings.
		selectionManager.selectId('settings-metadata', { openPanel: false })
	}
	const linkedDrafts = getLinkedDraftsContext()
</script>

{#if flowStore.val?.value?.failure_module}
	{@const draftPath = draftableScriptPath(flowStore.val.value.failure_module)}
	<!-- svelte-ignore a11y_click_events_have_key_events -->
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="relative">
		<Button
			variant="default"
			unifiedSize="sm"
			wrapperClasses={compact ? undefined : twMerge('min-w-36', small ? 'max-w-52' : 'max-w-64')}
			id="flow-editor-error-handler"
			selected={selectionManager.getSelectedId()?.includes('failure')}
			onClick={() => {
				if (flowStore.val?.value?.failure_module) {
					selectionManager.selectId('failure')
				}
			}}
		>
			<Bug size={14} class="shrink-0" />
			{#if !compact}
				<div class="truncate grow min-w-0 text-center text-xs">
					{flowStore.val.value.failure_module?.summary ||
						(flowStore.val.value.failure_module?.value.type === 'rawscript'
							? `${flowStore.val.value.failure_module?.value.language}`
							: 'TBD')}
				</div>
				{#if draftPath && linkedDrafts?.has('script', draftPath)}
					<Tooltip class="shrink-0">
						<Pencil size={12} class="text-indigo-500 dark:text-indigo-400" />
						{#snippet text()}Test runs use your draft of {draftPath}{/snippet}
					</Tooltip>
				{/if}

				<button
					title="Delete failure script"
					type="button"
					class="ml-1"
					onclick={deleteFailureModule}
				>
					<X size={12} />
				</button>
			{/if}
		</Button>
		{#if compact}
			<button
				title="Delete failure script"
				type="button"
				class="absolute -top-1.5 -right-1.5 rounded-full bg-surface border border-border p-0.5 hover:bg-surface-hover"
				onclick={deleteFailureModule}
			>
				<X size={10} />
			</button>
		{/if}
	</div>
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
			<Button
				unifiedSize="sm"
				wrapperClasses={compact ? undefined : 'min-w-36'}
				title={`Add failure module`}
				variant="default"
				id={`flow-editor-add-step-error-handler-button`}
				nonCaptureEvent
				startIcon={{ icon: Bug }}
				iconOnly={compact}
			>
				{#if !compact}
					Error Handler
				{/if}
			</Button>
		{/snippet}
	</InsertModulePopover>
{/if}
