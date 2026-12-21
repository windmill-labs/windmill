<script lang="ts">
	import { Plus, AlertCircle, AlertTriangle } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import type { ScriptLang } from '$lib/gen'
	import { initialCode } from '$lib/script_helpers'
	import DefaultScripts from '../DefaultScripts.svelte'
	import PickerPopover from '../meltComponents/Popover.svelte'
	import RunnableSelector from '../apps/editor/settingsPanel/mainInput/RunnableSelector.svelte'
	import InsertModuleInner from '../flows/map/InsertModuleInner.svelte'
	import PanelSection, {
		SUBTLE_PANEL_TITLE
	} from '../apps/editor/settingsPanel/common/PanelSection.svelte'
	import Popover from '../Popover.svelte'

	import { isRunnableByPath, isRunnableByName } from '../apps/inputType'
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

	let open = $state(false)

	function addRunnable(runnable: NonNullable<Runnable>) {
		const linked = isRunnableByPath(runnable)
		const id = runnableIdFromPath(linked ? runnable.path : runnable.name, runnables)
		runnables[id] = linked ? runnable : { ...runnable, name: id }
		open = false
		onSelect?.(id)
	}

	function addInline(
		language: ScriptLang,
		content = initialCode(language, 'script', 'flow'),
		name = 'new_script'
	) {
		addRunnable({ type: 'inline', name, inlineScript: { language, content } })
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
			<RunnableSelector
				rawApps
				unusedInlineScripts={[]}
				on:pick={({ detail: { runnable, fields } }) => {
					if (isRunnableByPath(runnable)) {
						addRunnable({ ...runnable, fields })
					} else if (
						isRunnableByName(runnable) &&
						runnable.inlineScript?.language &&
						runnable.inlineScript.language !== 'frontend'
					) {
						addInline(runnable.inlineScript.language, runnable.inlineScript.content, runnable.name)
					}
				}}
			>
				{#snippet trigger(browse, pickPath, loading, cancelPick)}
					<PickerPopover
						bind:isOpen={
							() => open,
							(next) => {
								open = next
								if (!next) cancelPick()
							}
						}
						usePointerDownOutside
						closeFocus="#create-background-runnable"
						floatingConfig={{
							placement: 'right-start',
							gutter: 8,
							overflowPadding: 12,
							flip: true,
							fitViewport: true
						}}
						contentClasses="p-2 h-[480px] has-[[data-step-home]]:h-auto max-w-[calc(100vw-24px)] max-h-[calc(100vh-24px)] flex flex-col bg-surface"
					>
						{#snippet triggerButton(props)}
							<Button
								{...props}
								id="create-background-runnable"
								aria-label="Add to backend"
								title="Add to backend"
								variant="subtle"
								unifiedSize="xs"
								startIcon={{ icon: Plus }}
								iconOnly
								selected={open}
							/>
						{/snippet}
						{#snippet content({ close })}
							<InsertModuleInner
								appMode
								on:close={close}
								on:new={({ detail }) => {
									if (!loading && detail.inlineScript) addInline(detail.inlineScript.language)
								}}
								on:pickScript={({ detail: { path } }) =>
									pickPath(path, path.startsWith('hub/') ? 'hubscript' : 'script')}
								on:pickFlow={({ detail }) => pickPath(detail.path, 'flow')}
								on:pickAgent={({ detail }) => pickPath(detail.path, 'agent')}
								on:browse={({ detail }) => {
									if (loading) return
									close()
									browse(detail)
								}}
							/>
							{#if loading}
								<div class="px-3 py-1 text-xs text-secondary" role="status">Loading source…</div>
							{/if}
						{/snippet}
					</PickerPopover>
				{/snippet}
			</RunnableSelector>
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
				<div class="px-1 text-xs text-secondary">No scripts or flows yet</div>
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
