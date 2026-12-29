<script lang="ts">
	import { AlertCircle, AlertTriangle } from 'lucide-svelte'
	import DefaultScripts from '../DefaultScripts.svelte'
	import RawAppRunnablePicker from './RawAppRunnablePicker.svelte'
	import PanelSection, {
		SUBTLE_PANEL_TITLE
	} from '../apps/editor/settingsPanel/common/PanelSection.svelte'
	import Popover from '../Popover.svelte'

	import { isRunnableByPath } from '../apps/inputType'
	import type { Runnable } from './utils'
	import { runnableIdFromPath } from './runnableId'
	import { rawAppLintStore } from './lintStore'
	import RunnableRow from './RunnableRow.svelte'

	interface Props {
		/** Read-only; the editor switches selection through `onSelect`. */
		selectedRunnable: string | undefined
		runnables: Record<string, Runnable>
		onSelect?: (id: string) => void
		onEdit: (id: string) => void
		/** The editor deletes and moves the selection off it in one tick. Required:
		 * the row's Delete does nothing without it. */
		onDelete: (id: string) => void
	}

	let { selectedRunnable, runnables = $bindable(), onSelect, onEdit, onDelete }: Props = $props()

	// Subscribe to lint store for reactive updates
	let lintSnapshot = $state(rawAppLintStore.getSnapshot())

	$effect(() => {
		const unsubscribe = rawAppLintStore.subscribe((s) => {
			lintSnapshot = s
		})
		return unsubscribe
	})

	const errorCount = $derived(
		Object.values(lintSnapshot.errors).reduce((acc, arr) => acc + arr.length, 0)
	)
	const warningCount = $derived(
		Object.values(lintSnapshot.warnings).reduce((acc, arr) => acc + arr.length, 0)
	)

	function addRunnable(runnable: NonNullable<Runnable>) {
		const linked = isRunnableByPath(runnable)
		const id = linked
			? runnableIdFromPath(runnable.path, runnables, runnable.name)
			: runnableIdFromPath(runnable.name, runnables)
		runnables[id] = linked ? runnable : { ...runnable, name: id }
		onSelect?.(id)
	}
</script>

<PanelSection
	size="sm"
	fullHeight={false}
	title="Backend"
	titleClass={SUBTLE_PANEL_TITLE}
	id="app-editor-runnable-panel"
>
	{#snippet action()}
		<div class="flex items-center">
			<DefaultScripts noText size="xs3" />
			<RawAppRunnablePicker id="create-background-runnable" onPick={addRunnable} />
		</div>
	{/snippet}
	<div class="w-full">
		<div class="flex flex-col gap-1 w-full">
			{#if Object.keys(runnables ?? {}).length > 0}
				{#each Object.entries(runnables ?? {}) as [id, runnable] (id)}
					{#if runnable}
						<RunnableRow
							{id}
							{runnable}
							isSelected={selectedRunnable === id}
							onSelect={() => onSelect?.(id)}
							onDelete={() => onDelete(id)}
							onEdit={() => onEdit(id)}
						/>
					{/if}
				{/each}
			{:else}
				<div class="px-1 text-xs text-secondary">No backend functions yet</div>
			{/if}
		</div>

		{#if errorCount > 0 || warningCount > 0}
			<Popover notClickable placement="right">
				<div
					class="flex items-center gap-2 px-2 py-1.5 mt-2 rounded border text-xs
					{errorCount > 0
						? 'bg-red-50 dark:bg-red-900/20 border-red-200 dark:border-red-800'
						: 'bg-yellow-50 dark:bg-yellow-900/20 border-yellow-200 dark:border-yellow-800'}"
				>
					{#if errorCount > 0}
						<span class="flex items-center gap-1 text-red-600 dark:text-red-400">
							<AlertCircle size={14} />
							{errorCount} error{errorCount !== 1 ? 's' : ''}
						</span>
					{/if}
					{#if warningCount > 0}
						<span class="flex items-center gap-1 text-yellow-600 dark:text-yellow-400">
							<AlertTriangle size={14} />
							{warningCount} warning{warningCount !== 1 ? 's' : ''}
						</span>
					{/if}
				</div>
				{#snippet text()}
					<div class="max-w-md max-h-80 overflow-auto text-xs">
						{#if errorCount > 0}
							<div class="mb-2">
								<div class="font-semibold text-red-600 dark:text-red-400 mb-1">Errors</div>
								{#each Object.entries(lintSnapshot.errors) as [key, errors] (key)}
									{#if errors.length > 0}
										<div class="mb-1">
											<span class="font-medium text-secondary">{key}:</span>
											<ul class="ml-2 list-disc list-inside">
												{#each errors as error (error)}
													<li class="text-tertiary">
														Line {error.startLineNumber}: {error.message}
													</li>
												{/each}
											</ul>
										</div>
									{/if}
								{/each}
							</div>
						{/if}
						{#if warningCount > 0}
							<div>
								<div class="font-semibold text-yellow-600 dark:text-yellow-400 mb-1">Warnings</div>
								{#each Object.entries(lintSnapshot.warnings) as [key, warnings] (key)}
									{#if warnings.length > 0}
										<div class="mb-1">
											<span class="font-medium text-secondary">{key}:</span>
											<ul class="ml-2 list-disc list-inside">
												{#each warnings as warning (warning)}
													<li class="text-tertiary">
														Line {warning.startLineNumber}: {warning.message}
													</li>
												{/each}
											</ul>
										</div>
									{/if}
								{/each}
							</div>
						{/if}
					</div>
				{/snippet}
			</Popover>
		{/if}
	</div>
</PanelSection>
