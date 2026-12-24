<script lang="ts">
	import { Button } from '$lib/components/common'
	import { useLocalStorageValue } from '$lib/svelte5Utils.svelte'
	import { ChevronLeft, ChevronRight, X } from 'lucide-svelte'
	import type { OpenFlow } from '$lib/gen'
	import { onMount, untrack, type Snippet } from 'svelte'
	import { autoUpdate } from 'svelte-floating-ui/dom'
	import { loadStepDetails } from './stepDetails'

	interface Props {
		data: {
			stepTitle?: string
			stepPath?: string
			stepKind?: string
			stepDescription?: string
		}
		row: HTMLElement
		picker: HTMLElement
		onToggle: () => void
		workspace: string
		hubCode?: boolean
		flowGraph?: Snippet<[flow: OpenFlow]>
	}

	let { data, row, picker, onToggle, workspace, hubCode, flowGraph }: Props = $props()
	const preference = useLocalStorageValue('flowStep:showDetails', true, 'boolean')
	let panel: HTMLDivElement
	let content = $state<HTMLDivElement>()
	let left = $state(false)
	let narrow = $state(true)
	let openedRow = $state<HTMLElement>()
	const expanded = $derived(narrow ? openedRow === row : preference.val)
	const label = $derived(expanded ? 'Hide step details' : 'Show step details')

	// The top layer escapes the clipped picker without leaving its focus and outside-click boundary.
	onMount(() => panel.showPopover?.())
	$effect(() => {
		const anchor = row
		untrack(() => content?.scrollTo(0, 0))
		const frame = picker.closest('[data-popover]') ?? picker
		const list = anchor.closest('[data-step-list], [role="listbox"]') ?? picker
		return autoUpdate(anchor, panel, () => {
			const rect = anchor.getBoundingClientRect()
			const bounds = frame.getBoundingClientRect()
			const viewport = list.getBoundingClientRect()
			const rightSpace = window.innerWidth - bounds.right - 16
			const leftSpace = bounds.left - 16
			left = rightSpace < 260 && leftSpace > rightSpace
			const space = left ? leftSpace : rightSpace
			narrow = space < 180
			const width = expanded ? Math.min(300, narrow ? window.innerWidth - 16 : space) : 28
			const x = left ? bounds.left - 8 - width : bounds.right + 8
			panel.style.width = `${width}px`
			panel.style.left = `${Math.max(8, Math.min(x, window.innerWidth - width - 8))}px`
			panel.style.top = `${Math.max(8, Math.min(rect.top + (expanded ? -4 : 4), window.innerHeight - panel.offsetHeight - 8))}px`
			panel.style.visibility =
				rect.bottom <= viewport.top || rect.top >= viewport.bottom ? 'hidden' : 'visible'
		})
	})

	function toggle() {
		if (narrow) openedRow = expanded ? undefined : row
		else preference.val = !expanded
		onToggle()
	}

	export function handleKeydown(event: KeyboardEvent) {
		if (event.key === 'Escape' && narrow && expanded) {
			toggle()
		} else if (event.key === 'PageDown' || event.key === 'PageUp') {
			if (!expanded && event.key === 'PageDown') toggle()
			else if (content)
				content.scrollBy({ top: (event.key === 'PageDown' ? 1 : -1) * content.clientHeight })
			else return false
		} else return false
		event.preventDefault()
		event.stopPropagation()
		return true
	}

	type Details = Awaited<ReturnType<typeof loadStepDetails>>
	const cache = new Map<string, Details>()
	const path = $derived(data.stepPath)
	const kind = $derived(data.stepKind)
	let details = $state<Details>()
	let loading = $state(false)

	$effect(() => {
		const target = path
		const source = kind
		const ws = workspace
		details = undefined
		loading = false
		if (
			!expanded ||
			!target ||
			!ws ||
			(source !== 'hub' && source !== 'flow' && source !== 'script')
		)
			return
		// The Hub schema endpoint also returns the source code.
		if (source === 'hub' && !hubCode) return

		const key = `${ws}/${source}/${target}`
		if (cache.has(key)) {
			details = cache.get(key)
			return
		}
		loading = true
		let active = true
		const timer = setTimeout(async () => {
			try {
				const result = await loadStepDetails(source, target, ws)
				if (active) {
					cache.set(key, result)
					details = result
				}
			} catch {
				// The catalog summary remains available if a deployed version cannot be read.
			} finally {
				if (active) loading = false
			}
		}, 140)
		return () => {
			active = false
			clearTimeout(timer)
		}
	})

	const description = $derived(data.stepDescription?.trim() || details?.description)
	const graph = $derived(flowGraph && details?.flow)
	const showPath = $derived(!!path && path !== data.stepTitle)
</script>

<div
	bind:this={panel}
	popover="manual"
	data-step-popover
	class="fixed inset-auto m-0 overflow-hidden rounded-lg border-0 bg-surface-tertiary p-0 text-primary shadow-lg"
>
	<Button
		variant="subtle"
		unifiedSize="sm"
		iconOnly
		startIcon={{
			icon: narrow && expanded ? X : left === expanded ? ChevronRight : ChevronLeft,
			props: { size: 15 }
		}}
		wrapperClasses={expanded ? 'absolute right-1 top-1 z-10' : ''}
		btnClasses="size-7 text-tertiary"
		aria-label={label}
		aria-expanded={expanded}
		onClick={toggle}
	/>
	{#if expanded}
		<div
			bind:this={content}
			data-step-details
			class="flex {graph
				? 'max-h-[min(12rem,calc(50dvh-1rem))]'
				: 'max-h-[min(22rem,calc(100dvh-1rem))]'} flex-col gap-2 overflow-auto overscroll-contain p-3 text-xs leading-5 text-secondary break-words"
			role="status"
			aria-atomic="true"
			aria-keyshortcuts="PageDown PageUp"
		>
			<div class="pr-7 text-sm font-medium leading-5 text-emphasis">{data.stepTitle}</div>
			{#if description}
				<div class="whitespace-pre-line text-primary">{description}</div>
			{/if}
			{#if showPath || details?.inputs}
				<div class="flex flex-col gap-1 text-2xs leading-4 text-tertiary">
					{#if showPath}
						<div class="break-all">{path}</div>
					{/if}
					{#if details?.inputs}
						{#if details.inputs.length}
							<div class="flex flex-wrap items-center gap-1">
								<span>{details.required ? 'Required inputs' : 'Inputs'}</span>
								{#each details.inputs as input (input)}
									<code class="rounded bg-surface-secondary px-1 break-all">{input}</code>
								{/each}
							</div>
						{:else}
							<div>No inputs</div>
						{/if}
					{/if}
				</div>
			{/if}
			{#if !description && !details?.inputs}
				<div class="text-tertiary"
					>{loading ? 'Loading details…' : 'No additional details available.'}</div
				>
			{/if}
		</div>
		{#if graph}
			{#key graph}
				<div class="h-[min(20rem,50dvh)] border-t border-border-light" data-step-graph>
					{@render flowGraph?.(graph)}
				</div>
			{/key}
		{/if}
	{/if}
</div>
