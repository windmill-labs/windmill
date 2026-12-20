<script lang="ts">
	import { Menu, Menubar, MenuItem } from '$lib/components/meltComponents'
	import { Check } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import { twMerge } from 'tailwind-merge'
	import VirtualList from '@tutorlatin/svelte-tiny-virtual-list'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import type { Snippet } from 'svelte'
	import type { AnyMeltElement } from '@melt-ui/svelte'

	type Entry = { id: string; label?: string | null; status?: string }
	interface Props {
		unit: 'Step' | 'Branch' | 'Iteration'
		count: number
		entries: () => Entry[]
		selectedIndex?: number
		trigger: Snippet<[AnyMeltElement]>
		onChoose: (id: string, index: number, query: string) => void
	}

	let { unit, count, entries, selectedIndex = -1, trigger, onChoose }: Props = $props()
	let filter = $state('')
	let failedOnly = $state(false)
	let isOpen = $state(false)
	let menu: Menu | undefined = $state(undefined)
	const plural = $derived(unit === 'Branch' ? 'branches' : unit === 'Step' ? 'steps' : 'iterations')
	const choices = $derived(isOpen ? entries() : [])
	const searchable = $derived(count > 6)
	const hasLabels = $derived(choices.some((entry) => entry.label))
	const failures = $derived(choices.filter((entry) => entry.status === 'Failed').length)
	const items = $derived.by(() => {
		const query = filter.trim().toLowerCase()
		return choices.flatMap((entry, index) => {
			if (failedOnly && entry.status !== 'Failed') return []
			if (
				query &&
				!`#${index + 1}`.includes(query) &&
				!entry.label?.toLowerCase().includes(query) &&
				!(unit === 'Step' && entry.id.toLowerCase().includes(query))
			)
				return []
			return [{ ...entry, index }]
		})
	})

	function choose({ id, index }: (typeof items)[number]) {
		const query = filter.trim()
		menu?.close()
		onChoose(id, index, query)
	}

	function onKeydown(event: KeyboardEvent) {
		if (event.key !== 'Enter' || !items.length) return
		event.preventDefault()
		const n = Number(filter.trim().replace(/^#/, ''))
		choose(items.find((item) => item.index + 1 === n) ?? items[0])
	}
</script>

<Menubar>
	{#snippet children({ createMenu })}
		<Menu
			triggerAsChild
			initialFocus={searchable ? 'input' : undefined}
			class="h-auto"
			on:open={() => (isOpen = true)}
			on:close={() => {
				isOpen = false
				filter = ''
				failedOnly = false
			}}
			{createMenu}
			menuClass="w-72 max-w-[calc(100vw-1rem)]"
			placement="bottom"
			bind:this={menu}
			usePointerDownOutside
		>
			{#snippet triggr({ trigger: builder })}{@render trigger(builder)}{/snippet}

			{#snippet children({ item: childrenItem })}
				<div class="flex w-full flex-col gap-1 px-1">
					{#if searchable}
						<div class="flex items-center gap-1">
							<TextInput
								bind:value={filter}
								size="xs"
								inputProps={{
									onkeydown: onKeydown,
									placeholder:
										unit === 'Step'
											? 'Step # or name'
											: hasLabels
												? `${unit} # or label`
												: `${unit} #`
								}}
							/>
							{#if failures}
								<Button
									variant="default"
									selected={failedOnly}
									unifiedSize="xs"
									aria-pressed={failedOnly}
									title={failedOnly ? `Show all ${plural}` : `Show failed ${plural} only`}
									wrapperClasses="shrink-0"
									onClick={() => (failedOnly = !failedOnly)}
								>
									Failed ({failures})
								</Button>
							{/if}
						</div>
					{/if}
					{#key items}
						{#if items.length > 0}
							<VirtualList
								height={Math.min(items.length, 10) * 28}
								width="100%"
								itemCount={items.length}
								itemSize={28}
							>
								{#snippet header()}{/snippet}
								{#snippet footer()}{/snippet}
								{#snippet item({ index: idx, style })}
									{@const entry = items[idx]}
									<div {style}>
										<MenuItem
											class={twMerge(
												'flex h-7 w-full items-center gap-2 whitespace-nowrap px-2 text-left text-xs text-primary hover:bg-surface-hover data-[highlighted]:bg-surface-hover',
												entry.index === selectedIndex ? 'bg-surface-selected' : ''
											)}
											onClick={() => choose(entry)}
											item={childrenItem}
										>
											<span class="w-3 shrink-0"
												>{#if entry.index === selectedIndex}<Check size={12} />{/if}</span
											>
											#{entry.index + 1}
											{#if entry.label}
												<span class="truncate text-secondary" title={entry.label}
													>{entry.label}</span
												>
											{/if}
											<span
												class="ml-auto shrink-0 text-2xs font-normal {entry.status === 'Failed'
													? 'text-red-600 dark:text-red-400'
													: 'text-secondary'}"
											>
												{entry.status ?? ''}
											</span>
										</MenuItem>
									</div>
								{/snippet}
							</VirtualList>
						{:else}
							<div class="text-xs text-secondary py-2 px-2">No matching {plural}</div>
						{/if}
					{/key}
				</div>
			{/snippet}
		</Menu>
	{/snippet}
</Menubar>
