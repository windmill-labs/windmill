<script lang="ts">
	import { stopPropagation } from 'svelte/legacy'

	import { getContext, untrack } from 'svelte'
	import SubGridEditor from '../../editor/SubGridEditor.svelte'
	import type { AppEditorContext, AppViewerContext, ComponentCustomCSS } from '../../types'
	import { push } from '$lib/history.svelte'
	import { initCss } from '../../utils'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import { deepEqual } from 'fast-equals'
	import { initOutput } from '../../editor/appUtils'
	import { findGridItem } from '../../editor/appUtilsCore'
	import InitializeComponent from '../helpers/InitializeComponent.svelte'
	import { twMerge } from 'tailwind-merge'
	import ResolveStyle from '../helpers/ResolveStyle.svelte'

	interface Props {
		id: string
		componentContainerHeight: number
		customCss?:
			| ComponentCustomCSS<'horizontalsplitpanescomponent' | 'verticalsplitpanescomponent'>
			| undefined
		horizontal?: boolean
		panes: number[]
		render: boolean
	}

	let {
		id,
		componentContainerHeight,
		customCss = undefined,
		horizontal = false,
		panes,
		render
	}: Props = $props()

	const {
		app,
		focusedGrid,
		selectedComponent,
		componentControl,
		worldStore,
		connectingInput,
		isEditor,
		mode
	} = getContext<AppViewerContext>('AppViewerContext')

	//used so that we can count number of outputs setup for first refresh
	initOutput($worldStore, untrack(() => id), {
		selectedPaneIndex: 0
	})

	let everRender = $state(untrack(() => render))

	$effect.pre(() => {
		render && !everRender && (everRender = true)
	})

	function onFocus(e: PointerEvent) {
		// The splitter starts its drag on mousedown, which the browser never fires once the
		// editor grid item has called preventDefault on this pointerdown to move the component.
		if (e.target instanceof Element && e.target.closest('.splitpanes__splitter')) {
			e.stopPropagation()
			if (!$connectingInput.opened) {
				$selectedComponent = [id]
			}
		}
		$focusedGrid = {
			parentComponentId: id,
			subGridIndex: 0
		}
	}

	const editorContext = getContext<AppEditorContext>('AppEditorContext')

	// The sizes the last divider drag wrote, until the effect that follows `panes` sees them.
	let draggedSizes: number[] | undefined

	function savePaneSizes(e: CustomEvent<{ size: number }[]>) {
		if (!isEditor || $mode !== 'dnd') return
		const data = findGridItem($app, id)?.data
		if (!data || !('panes' in data)) return
		// Whole percents that still add up to 100: the last pane takes the rounding remainder.
		const sizes = e.detail.map((pane) => Math.round(pane.size))
		sizes[sizes.length - 1] = 100 - sizes.slice(0, -1).reduce((a, b) => a + b, 0)
		if (deepEqual(sizes, data.panes)) return
		push(editorContext?.history, $app)
		draggedSizes = sizes
		data.panes = sizes
		$app = $app
	}

	let css = $state(initCss($app.css?.containercomponent, untrack(() => customCss)))

	$componentControl[untrack(() => id)] = {
		left: () => {
			if ($focusedGrid?.subGridIndex) {
				const index = $focusedGrid?.subGridIndex ?? 0
				if (index > 0) {
					$focusedGrid.subGridIndex = index - 1
					return true
				}
			}
			return false
		},
		right: () => {
			// subGridIndex can be 0
			if ($focusedGrid?.subGridIndex !== undefined) {
				const index = $focusedGrid?.subGridIndex ?? 0

				if (index < panes.length - 1) {
					$focusedGrid.subGridIndex = index + 1
					return true
				}
			}
			return false
		}
	}

	let sumedup = $state(untrack(() => panes).map((x) => (x / panes.reduce((a, b) => a + b, 0)) * 100))
	$effect.pre(() => {
		let ns = panes.map((x) => (x / panes.reduce((a, b) => a + b, 0)) * 100)
		if (deepEqual(ns, sumedup)) return
		if (deepEqual(panes, draggedSizes)) {
			// The Splitpanes already shows these sizes. Writing them in place keeps its key:
			// a new array would remount every component inside the panes.
			draggedSizes = undefined
			ns.forEach((size, i) => (sumedup[i] = size))
		} else {
			sumedup = ns
		}
	})
</script>

{#each Object.keys(css ?? {}) as key (key)}
	<ResolveStyle
		{id}
		{customCss}
		{key}
		bind:css={css[key]}
		componentStyle={$app.css?.[
			horizontal ? 'horizontalsplitpanescomponent' : 'verticalsplitpanescomponent'
		]}
	/>
{/each}

<InitializeComponent {id} />

{#if everRender}
	<!-- svelte-ignore a11y_no_static_element_interactions -->
	<div class="h-full w-full border" onpointerdown={onFocus}>
		{#key sumedup}
			<Splitpanes {horizontal} on:resized={savePaneSizes}>
				{#each sumedup as paneSize, index (index)}
					<Pane size={paneSize} minSize={20}>
						<!-- svelte-ignore a11y_no_static_element_interactions -->
						<div
							class="w-full h-full"
							onpointerdown={stopPropagation(() => {
								$selectedComponent = [id]
								$focusedGrid = {
									parentComponentId: id,
									subGridIndex: index
								}
							})}
						>
							{#if $app.subgrids?.[`${id}-${index}`]}
								<SubGridEditor
									visible={render}
									{id}
									shouldHighlight={$focusedGrid?.subGridIndex === index}
									class={twMerge(
										css?.container?.class,
										horizontal ? 'wm-horizontal-split-panes' : 'wm-vertical-split-panes'
									)}
									style={css?.container?.style}
									subGridId={`${id}-${index}`}
									containerHeight={horizontal ? undefined : componentContainerHeight - 8}
									onFocus={() => {
										if (!$connectingInput.opened) {
											$selectedComponent = [id]
											$focusedGrid = {
												parentComponentId: id,
												subGridIndex: index
											}
											$worldStore.outputsById[id].selectedPaneIndex.set(index)
										}
									}}
								/>
							{/if}
						</div>
					</Pane>
				{/each}
			</Splitpanes>
		{/key}
	</div>
{:else}
	{#each sumedup as _paneSize, index (index)}
		<SubGridEditor visible={false} {id} subGridId={`${id}-${index}`} />
	{/each}
{/if}
