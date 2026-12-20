<script lang="ts">
	import { getContext } from 'svelte'
	import { innerWidth } from 'svelte/reactivity/window'
	import { Pencil } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import { orderedYamlStringify } from '$lib/utils/orderedYaml'
	import { scriptLangToEditorLang } from '$lib/scripts'
	import type { FlowEditorContext } from './types'
	import type { FlowDiffManager } from './flowDiffManager.svelte'

	let { manager, id }: { manager: FlowDiffManager; id: string } = $props()
	const editor = getContext<FlowEditorContext | undefined>('FlowEditorContext')
	const comparison = $derived(manager.moduleDiff(id))
	const pending = $derived(editor && manager.editModeEnabled && manager.moduleActions[id]?.pending)
	const edited = $derived(pending && manager.isManuallyEdited(id))
	const revised = $derived(pending && manager.revisedByAi(id))
	const editing = $derived(comparison?.editId)
	const narrow = $derived((innerWidth.current ?? 0) < 535)
	const previous = $derived(comparison && orderedYamlStringify(comparison.original))
	const current = $derived(comparison && orderedYamlStringify(comparison.current))
	let display = $state<'changes' | 'yaml'>('changes')
	const focus = $derived(display === 'changes' && comparison?.focus)
	function close() {
		manager.showModuleDiff(undefined)
	}
	function decide(keep: boolean) {
		if (!editor || !pending) return
		if (keep) manager.acceptModule(id, editor.flowStore)
		else manager.rejectModule(id, editor.flowStore)
		close()
	}
</script>

{#snippet displayMode()}
	<ToggleButtonGroup bind:selected={display} ariaLabel="Compare changes" noWFull>
		{#snippet children({ item })}
			<ToggleButton size="sm" value="changes" label="Changes" {item} />
			<ToggleButton size="sm" value="yaml" label="YAML" {item} />
		{/snippet}
	</ToggleButtonGroup>
{/snippet}

{#if comparison}
	<Modal
		title={comparison.title}
		description={comparison.description}
		class={focus && !focus.code ? 'w-full sm:max-w-xl' : 'w-full sm:max-w-5xl'}
		bind:open={
			() => true,
			(value) => {
				if (!value) close()
			}
		}
		manageFocus
		enterConfirms={false}
		fitHeight
		kind="X"
	>
		{#snippet settings()}
			{#if comparison?.focus && !narrow}
				<div class="-mt-1 mr-2">{@render displayMode()}</div>
			{/if}
		{/snippet}
		{#if comparison?.focus && narrow}
			<div class="mb-3">{@render displayMode()}</div>
		{/if}
		{#if focus}
			{#if focus.rows.length}
				<div class="flex flex-col gap-3">
					{#each focus.rows as row (row)}
						<div class="space-y-1">
							<div class="font-medium text-sm break-words">{row.label}</div>
							<div class="grid grid-cols-1 sm:grid-cols-2 gap-3 rounded-md border p-3">
								{#each [row.before, row.after] as text, i (i)}
									<div class="min-w-0">
										<div class="text-xs text-secondary mb-1"
											>{i === 0 ? 'Before' : pending ? 'Draft' : 'After'}</div
										>
										<div class="whitespace-pre-wrap [overflow-wrap:anywhere] text-primary"
											>{text}</div
										>
									</div>
								{/each}
							</div>
						</div>
					{/each}
				</div>
			{/if}
			{#if focus.code}
				<div class="rounded-md border overflow-auto" class:mt-4={!!focus.rows.length}>
					{#await import('$lib/components/copilot/chat/ToolCodeDiffView.svelte') then Component}
						<Component.default
							diff={{ ...focus.code, lang: scriptLangToEditorLang(focus.code.language) }}
						/>
					{/await}
				</div>
			{/if}
		{:else}
			<div class="h-[min(60vh,38rem)] min-w-0 mt-2">
				{#await import('$lib/components/DiffEditor.svelte') then Component}
					<Component.default
						open
						automaticLayout
						inlineDiff={narrow}
						className="h-full"
						defaultLang="yaml"
						defaultOriginal={previous}
						defaultModified={current}
						readOnly
					/>
				{/await}
			</div>
		{/if}
		{#if pending}
			<div class="mt-4 flex flex-wrap items-center justify-end gap-2">
				{#if editing}
					<Button
						variant="subtle"
						unifiedSize="sm"
						wrapperClasses="mr-auto"
						startIcon={{ icon: Pencil }}
						onClick={() => {
							if (editing) editor?.selectionManager.selectId(editing, { openPanel: true })
							close()
						}}>Edit</Button
					>
				{/if}
				<Button variant="subtle" destructive unifiedSize="sm" onClick={() => decide(false)}>
					{edited ? 'Revert edits' : revised ? 'Restore my edits' : 'Reject'}
				</Button>
				<Button variant="accent" unifiedSize="sm" onClick={() => decide(true)}>
					{edited ? 'Keep edits' : 'Keep'}
				</Button>
			</div>
		{/if}
	</Modal>
{/if}
