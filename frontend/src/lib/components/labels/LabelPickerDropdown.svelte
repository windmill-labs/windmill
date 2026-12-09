<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import GenericDropdown from '$lib/components/select/GenericDropdown.svelte'
	import {
		inputBaseClass,
		inputBorderClass,
		inputSizeClasses
	} from '$lib/components/text_input/TextInput.svelte'
	import { clickOutside } from '$lib/utils'
	import type { Label } from '$lib/gen'
	import { Check, Pen, Plus } from 'lucide-svelte'
	import { tick } from 'svelte'
	import { twMerge } from 'tailwind-merge'
	import LabelForm from './LabelForm.svelte'
	import { LABEL_COLOR_SWATCHES } from './labelColors'
	import { labelCache, labelColorOf, labelSections } from './labelStore'

	interface Props {
		/** The workspace the labels belong to — not necessarily the one being navigated. */
		workspace: string | undefined
		/** Every label of the workspace, coloured or not. */
		labels: Label[]
		/** Names on the item, shown ticked. */
		picked: string[]
		open: boolean
		/** A label was chosen or created: the caller puts it on its item, taking off any other
		 * label of its group, so a group shows one tick at most. */
		onPick: (name: string) => void
		/** A ticked label was chosen: the caller takes it off its item. */
		onUnpick: (name: string) => void
		/** The registry changed, so the caller can refresh its copy of `labels`. */
		onLabelsChanged?: () => void
		inputClass?: string
	}

	let {
		workspace,
		labels,
		picked,
		open = $bindable(),
		onPick,
		onUnpick,
		onLabelsChanged,
		inputClass = ''
	}: Props = $props()

	type Page = { kind: 'list' } | { kind: 'form'; existing?: Label; initialName: string }

	// The "New label" row, which the arrow keys reach after the labels.
	const NEW_ROW = Symbol('new label')

	let page = $state<Page>({ kind: 'list' })
	let filterText = $state('')
	let inputEl: HTMLInputElement | undefined = $state()
	let listEl: HTMLUListElement | undefined = $state()
	let formEl: HTMLDivElement | undefined = $state()
	let listHeight = $state(0)
	let formHeight = $state(0)
	// The highlighted row, held by name so it stays on its label when the list reloads. Unset,
	// or naming a label no longer listed, it is the first row.
	let activeKey: string | typeof NEW_ROW | undefined = $state()

	let choices = $derived(
		labels.filter((l) => l.name.toLowerCase().includes(filterText.trim().toLowerCase()))
	)
	let trimmedFilter = $derived(filterText.trim())
	let onForm = $derived(page.kind === 'form')

	let registry = $derived(workspace ? $labelCache[workspace] : undefined)
	let groups = $derived(registry?.groups ?? [])
	let sections = $derived(labelSections(choices, groups).filter((s) => s.labels.length > 0))
	// The order the rows are drawn in, which the arrow keys follow.
	let ordered = $derived(sections.flatMap((s) => s.labels))
	let rows: (string | typeof NEW_ROW)[] = $derived([...ordered.map((l) => l.name), NEW_ROW])
	let activeIndex = $derived(activeKey == undefined ? 0 : Math.max(0, rows.indexOf(activeKey)))
	let active = $derived(rows[activeIndex])

	// The two pages are stacked, so the frame has to be told which one's height to
	// take; GenericDropdown measures this element every frame and animates its own
	// box to match, which is what makes the page change grow and shrink smoothly.
	let frameHeight = $derived(onForm ? formHeight : listHeight)

	export function reset() {
		page = { kind: 'list' }
		filterText = ''
		activeKey = undefined
	}

	export function focus() {
		inputEl?.focus()
	}

	async function openForm(existing?: Label) {
		page = { kind: 'form', existing, initialName: existing ? '' : trimmedFilter }
		// The form sits in the dropdown's portal, away from the filter input, so its keys reach
		// `onFormKeydown` only from focus inside it. A new label's name field takes focus itself.
		// `preventScroll`: the frame clips the sliding pages, and a focus scroll would shift them.
		if (existing) {
			await tick()
			formEl?.focus({ preventScroll: true })
		}
	}

	function moveActive(by: 1 | -1) {
		activeKey = rows[Math.min(Math.max(activeIndex + by, 0), rows.length - 1)]
		tick().then(() => listEl?.querySelector('[data-active]')?.scrollIntoView({ block: 'nearest' }))
	}

	function backToList() {
		page = { kind: 'list' }
		inputEl?.focus()
	}

	// Creating a label from the picker means the user wants it on the item, so the save
	// ticks it. Editing one leaves the item as it is: the pen was clicked to fix the label.
	function onSaved(name: string) {
		const wasCreating = page.kind === 'form' && page.existing == undefined
		onLabelsChanged?.()
		if (wasCreating) {
			onPick(name)
		}
		backToList()
	}

	function toggle(name: string) {
		if (picked.includes(name)) {
			onUnpick(name)
		} else {
			onPick(name)
		}
	}

	function onKeydown(e: KeyboardEvent) {
		if (e.key === 'Escape') {
			// Escape steps back one page of the picker, and nothing else. Left to bubble it
			// also reaches whatever encloses us — a drawer or dialog closes on it.
			e.preventDefault()
			e.stopPropagation()
			if (onForm) {
				backToList()
			} else {
				open = false
			}
			return
		}
		if (onForm) {
			return
		}
		const row = active
		const input = e.currentTarget as HTMLInputElement
		if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
			e.preventDefault()
			moveActive(e.key === 'ArrowDown' ? 1 : -1)
		} else if (e.key === 'Enter') {
			e.preventDefault()
			if (row === NEW_ROW) {
				openForm()
			} else {
				toggle(row)
			}
		} else if (e.key === 'ArrowRight' && input.selectionStart === input.value.length) {
			// → opens the row's form, as its pen or the "New label" button does, once the caret
			// has no text left to move over.
			e.preventDefault()
			openForm(row === NEW_ROW ? undefined : ordered[activeIndex])
		}
	}

	// ← leads back only from the form itself, where an existing label's form puts focus: in a
	// field the key is the field's, and leaving drops what the form has not saved.
	function onFormKeydown(e: KeyboardEvent) {
		if (e.key === 'Escape' || (e.key === 'ArrowLeft' && e.target === e.currentTarget)) {
			e.preventDefault()
			e.stopPropagation()
			backToList()
		}
	}
</script>

<div class="relative" use:clickOutside={{ onClickOutside: () => (open = false) }}>
	<!-- svelte-ignore a11y_autofocus -->
	<input
		bind:this={inputEl}
		bind:value={filterText}
		autofocus
		autocomplete="off"
		type="text"
		placeholder="label"
		oninput={() => (activeKey = undefined)}
		onkeydown={onKeydown}
		onpointerdown={() => (open = true)}
		class={twMerge(
			inputBaseClass,
			inputSizeClasses.sm,
			inputBorderClass({ forceFocus: open }),
			'w-full',
			inputClass
		)}
	/>
</div>

<GenericDropdown
	{open}
	listAutoWidth={false}
	getInputRect={inputEl && (() => inputEl!.getBoundingClientRect())}
	innerClass="w-64"
	maxHeight={400}
>
	<!-- Both pages stay mounted so the slide has something to slide; the frame clips
	     them and only the active one contributes its height. -->
	<div
		class="relative overflow-hidden transition-[height] duration-200 ease-out"
		style="height: {frameHeight}px"
	>
		<div
			bind:clientHeight={listHeight}
			class="absolute inset-x-0 top-0 transition-transform duration-200 ease-out"
			style="transform: translateX({onForm ? '-100%' : '0'})"
			inert={onForm}
		>
			<ul bind:this={listEl} class="flex flex-col max-h-56 overflow-y-auto">
				{#each sections as section (section.group?.name ?? '')}
					{#if groups.length > 0}
						<li class="px-3 pt-2 pb-0.5 text-2xs font-semibold text-secondary" role="presentation">
							{section.group?.name ?? 'No group'}
						</li>
					{/if}
					{#each section.labels as choice (choice.name)}
						{@const ticked = picked.includes(choice.name)}
						<li
							data-active={choice.name === active ? '' : undefined}
							class="flex flex-row items-center gap-1 pr-1 {choice.name === active
								? 'bg-surface-hover'
								: ''}"
							onpointermove={() => (activeKey = choice.name)}
						>
							<!-- A click leaves focus in the filter, which takes the arrow keys and typing. -->
							<button
								class="flex flex-row items-center gap-2 min-w-0 flex-1 py-2 pl-3 text-left text-xs text-primary"
								aria-pressed={ticked}
								onmousedown={(e) => e.preventDefault()}
								onclick={() => toggle(choice.name)}
							>
								<Check size={12} class="shrink-0 {ticked ? '' : 'invisible'}" />
								<span
									class="block w-2 h-2 rounded-full shrink-0 {LABEL_COLOR_SWATCHES[
										labelColorOf($labelCache, workspace, choice.name) ?? 'blue'
									]}"
								></span>
								<span class="truncate">{choice.name}</span>
							</button>
							<Button
								variant="subtle"
								unifiedSize="2xs"
								startIcon={{ icon: Pen }}
								iconOnly
								aria-label="Edit label {choice.name}"
								onClick={() => openForm(choice)}
							/>
						</li>
					{/each}
				{/each}
				{#if ordered.length === 0}
					<li class="py-6 px-4 text-center text-xs text-secondary">
						{trimmedFilter ? 'No matching label' : 'No label yet'}
					</li>
				{/if}
			</ul>
			<div class="flex border-t">
				<Button
					variant="default"
					unifiedSize="sm"
					wrapperClasses="flex-1"
					btnClasses="rounded-none border-0 {active === NEW_ROW ? 'bg-surface-hover' : ''}"
					startIcon={{ icon: Plus }}
					onpointermove={() => (activeKey = NEW_ROW)}
					onClick={() => openForm()}
				>
					New label
				</Button>
			</div>
		</div>
		<!-- svelte-ignore a11y_no_static_element_interactions -->
		<div
			bind:this={formEl}
			bind:clientHeight={formHeight}
			tabindex="-1"
			class="absolute inset-x-0 top-0 outline-none transition-transform duration-200 ease-out"
			style="transform: translateX({onForm ? '0' : '100%'})"
			inert={!onForm}
			onkeydown={onFormKeydown}
		>
			{#if page.kind === 'form'}
				{#key `${page.existing?.name ?? ''}:${page.initialName}`}
					<div class="p-3">
						<LabelForm
							{workspace}
							existing={page.existing}
							initialName={page.initialName}
							autofocus={page.existing == undefined}
							onBack={backToList}
							{onSaved}
						/>
					</div>
				{/key}
			{/if}
		</div>
	</div>
</GenericDropdown>
