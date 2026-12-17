<script lang="ts">
	import { stopPropagation } from 'svelte/legacy'

	import type { AppViewerContext, ContextPanelContext } from '$lib/components/apps/types'
	import { classNames } from '$lib/utils'
	import { ChevronDown, ChevronUp, Pointer } from 'lucide-svelte'
	import { getContext } from 'svelte'
	import { allsubIds } from '../../appUtils'
	import IdEditor from './IdEditor.svelte'
	import DocLink from '../../settingsPanel/DocLink.svelte'
	import ConfirmationModal from '$lib/components/common/confirmationModal/ConfirmationModal.svelte'
	import { planAppComponentRename, renameAppComponent, type RenameChange } from '../../appRename'

	interface Props {
		id: string
		name: string
		first?: boolean
		nested?: boolean
		color?: 'blue' | 'indigo'
		selectable?: boolean
		renamable?: boolean
		disabled?: boolean
		render?: boolean
		children?: import('svelte').Snippet<[any]>
	}

	let {
		id,
		name,
		first = false,
		nested = false,
		color = 'indigo',
		selectable = true,
		renamable = true,
		disabled = false,
		render = true,
		children
	}: Props = $props()

	const { manuallyOpened, search, hasResult } = getContext<ContextPanelContext>('ContextPanel')

	const { selectedComponent, app, hoverStore, allIdsInPath, connectingInput, worldStore } =
		getContext<AppViewerContext>('AppViewerContext')

	let subids = $derived($search != '' ? allsubIds($app, id) : [])
	let inSearch = $derived(
		$search != '' &&
			($hasResult[id] ||
				Object.entries($hasResult).some(([key, value]) => value && subids.includes(key)))
	)
	let open = $derived(
		$allIdsInPath.includes(id) || id == $selectedComponent?.[0] || $manuallyOpened[id] || inSearch
	)

	const hoverColor = {
		blue: 'hover:bg-blue-100 hover:text-blue-500 dark:hover:bg-frost-900 dark:hover:text-frost-100',
		indigo:
			'hover:bg-indigo-100 hover:text-indigo-500 dark:hover:bg-frost-900 dark:hover:text-indigo-300'
	}

	const openBackground = {
		blue: 'bg-blue-50 dark:bg-frost-800',
		indigo: 'bg-indigo-50 dark:bg-indigo-700/50'
	}

	const manuallyOpenColor = {
		blue: 'text-primary dark:text-gray-50 bg-gray-300 rounded-sm dark:bg-gray-600',
		indigo: 'text-primary bg-gray-300 dark:text-gray-50 rounded-sm dark:bg-gray-600'
	}

	const idClass = {
		blue: 'bg-blue-500 text-white',
		indigo: 'bg-indigo-500 text-white'
	}

	let pendingRename: { oldId: string; newId: string; changes: RenameChange[] } | undefined =
		$state(undefined)

	let pendingByComponent = $derived.by(() => {
		// A Map, not an object: component IDs like `toString` would hit Object.prototype.
		const groups = new Map<string, RenameChange[]>()
		for (const c of pendingRename?.changes ?? []) {
			groups.set(c.componentId, [...(groups.get(c.componentId) ?? []), c])
		}
		return [...groups.entries()]
	})

	function renameId(oldId: string, newId: string): void {
		const changes = planAppComponentRename($app, oldId, newId)
		if (changes.length > 0) {
			pendingRename = { oldId, newId, changes }
		} else {
			applyRename(oldId, newId)
		}
	}

	function applyRename(oldId: string, newId: string): void {
		renameAppComponent($app, oldId, newId)
		$app = $app
		$selectedComponent = [newId]
		delete $worldStore.outputsById[oldId]
	}
</script>

<ConfirmationModal
	open={!!pendingRename}
	type="info"
	alwaysPortal
	title="Update references to {pendingRename?.oldId}?"
	confirmationText={`Rename and update ${pendingRename?.changes.length} ${
		pendingRename?.changes.length === 1 ? 'reference' : 'references'
	}`}
	onConfirmed={() => {
		if (pendingRename) applyRename(pendingRename.oldId, pendingRename.newId)
		pendingRename = undefined
	}}
	onCanceled={() => (pendingRename = undefined)}
>
	<div class="flex flex-col gap-4 text-xs text-primary">
		<p>
			Renaming <span class="font-mono">{pendingRename?.oldId}</span> to
			<span class="font-mono">{pendingRename?.newId}</span> rewrites these references to it. Check each
			one: a local variable with the same name is renamed too.
		</p>
		<div class="flex flex-col gap-3 max-h-80 overflow-y-auto">
			{#each pendingByComponent as [componentId, changes] (componentId)}
				<div class="flex flex-col gap-1">
					<div class="text-xs font-semibold text-emphasis">{componentId}</div>
					{#each changes as change, i (i)}
						<div class="flex flex-col gap-0.5 pl-2 border-l">
							<div class="text-2xs text-secondary">{change.where}</div>
							<div class="font-mono text-2xs break-all text-secondary line-through"
								>{change.before}</div
							>
							<div class="font-mono text-2xs break-all">{change.after}</div>
						</div>
					{/each}
				</div>
			{/each}
		</div>
	</div>
</ConfirmationModal>

<!-- svelte-ignore a11y_click_events_have_key_events -->
<div class={render && ($search == '' || inSearch) ? '' : 'invisible h-0 overflow-hidden'}>
	{#if render && ($search == '' || inSearch)}
		<!-- svelte-ignore a11y_mouse_events_have_key_events -->
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			onmouseenter={stopPropagation(() => {
				if (id !== $hoverStore) {
					$hoverStore = id
				}
			})}
			onmouseleave={stopPropagation(() => {
				if ($hoverStore !== undefined) {
					$hoverStore = undefined
				}
			})}
			class={classNames(
				'flex items-center justify-between p-1 cursor-pointer gap-1 truncate',
				hoverColor[color],
				$selectedComponent?.includes(id)
					? openBackground[color]
					: $connectingInput.hoveredComponent === id
						? 'bg-[#fab157]'
						: 'bg-surface-secondary',
				first ? 'border-t' : '',
				nested ? 'border-l' : '',
				'transition-all'
			)}
			onclick={() => {
				if (!disabled) {
					$manuallyOpened[id] = $manuallyOpened[id] != undefined ? !$manuallyOpened[id] : true
				}
			}}
			id={`output-${id}`}
		>
			<div class="flex">
				<button
					disabled={!(selectable && !$selectedComponent?.includes(id)) || $connectingInput?.opened}
					title="Select component"
					onclick={stopPropagation(() => ($selectedComponent = [id]))}
					class="flex items-center ml-0.5 rounded-sm bg-surface-selected hover:text-primary text-primary"
				>
					<div
						class={classNames(
							'text-2xs  font-bold px-2 py-0.5 rounded-sm',
							$selectedComponent?.includes(id) ? idClass[color] : ''
						)}
					>
						{id}
					</div>
					{#if selectable && !$selectedComponent?.includes(id)}
						<div class="px-1">
							<Pointer size={14} />
						</div>
					{/if}
				</button>
				{#if selectable && renamable && $selectedComponent?.includes(id)}
					<div class="h-3">
						<IdEditor {id} onChange={({ oldId, newId }) => renameId(oldId, newId)} /></div
					>
				{/if}
			</div>
			<div class="text-2xs font-bold flex flex-row gap-2 items-center truncate">
				{#if ['ctx', 'state'].includes(id)}
					<DocLink
						docLink={id === 'state'
							? 'https://www.windmill.dev/docs/apps/outputs#state'
							: id === 'ctx'
								? 'https://www.windmill.dev/docs/apps/outputs#app-context'
								: ''}
						size="xs2"
					/>
				{/if}
				{name}
				<div class={classNames('bg-surface-secondary rounded-sm')}>
					{#if !open}
						<ChevronDown size={14} color="gray" />
					{:else if $manuallyOpened[id]}
						<ChevronUp size={14} class={manuallyOpenColor[color]} strokeWidth={4} />
					{:else}
						<ChevronUp size={14} color="gray" />
					{/if}
				</div>
			</div>
		</div>
	{/if}

	<div
		class="border-b {render && open
			? 'h-full'
			: 'h-0 overflow-hidden invisible'} {$connectingInput.hoveredComponent === id &&
		!$selectedComponent?.includes(id)
			? '  bg-orange-100/40'
			: ''}"
	>
		<div class={classNames(nested ? 'border-l ml-2' : '', open ? 'border-t' : '')}>
			{@render children?.({ render: open && render })}
		</div>
	</div>
</div>
