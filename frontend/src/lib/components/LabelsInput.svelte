<script lang="ts">
	import Button from './common/button/Button.svelte'
	import { Plus, Tag } from 'lucide-svelte'
	import type { Label } from '$lib/gen'
	import LabelBadge from './labels/LabelBadge.svelte'
	import LabelPickerDropdown from './labels/LabelPickerDropdown.svelte'
	import { labelCache, labelGroupOf, loadLabels } from './labels/labelStore'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		labels: string[] | undefined
		/**
		 * The workspace the edited item lives in, when it is not the operating one (the
		 * folder drawer opened from a cross-workspace picker). A color picked here is
		 * written there, so it must be where the item is.
		 */
		workspace?: string
		onchange?: () => void
		class?: string
		disabled?: boolean
	}

	let {
		labels = $bindable(),
		workspace: workspaceProp,
		onchange,
		class: clazz = '',
		disabled = false
	}: Props = $props()

	let workspace = $derived(workspaceProp ?? $operatingWorkspace)

	let adding = $state(false)
	let existingLabels: Label[] = $state([])
	let picker: LabelPickerDropdown | undefined = $state()

	// The chips need colors before the picker is ever opened, and `loadLabels` is
	// cached per workspace, so this costs one request per workspace.
	$effect(() => {
		if (workspace) {
			loadLabels(workspace).catch(() => {})
		}
	})

	// Always refetches: labels appear the moment anyone types a new one onto an
	// item, so a cached vocabulary would stop suggesting labels created since the
	// page loaded.
	async function loadExistingLabels() {
		if (!workspace) return
		try {
			existingLabels = await loadLabels(workspace, true)
		} catch {}
	}

	function startAdding() {
		picker?.reset()
		adding = true
		loadExistingLabels()
	}

	function addLabel(value: string) {
		const v = value.trim().slice(0, 50)
		if (!v) return
		if (!labels) {
			labels = []
		}
		if (labels.includes(v)) {
			return
		}
		// An item takes one label of a group: the new one takes the old one's place. Only
		// this picker applies it; the API stores whatever labels it is sent.
		const group = labelGroupOf($labelCache, workspace, v)
		const inGroup = (l: string) =>
			group != undefined && labelGroupOf($labelCache, workspace, l) === group
		const at = labels.findIndex(inGroup)
		const kept = labels.filter((l) => !inGroup(l))
		labels = at === -1 ? [...kept, v] : [...kept.slice(0, at), v, ...kept.slice(at)]
		onchange?.()
	}

	function removeLabel(label: string) {
		if (labels) {
			labels = labels.filter((l) => l !== label)
			onchange?.()
		}
	}
</script>

<div class="inline-flex items-center gap-1 ml-0.5 h-5 {clazz}">
	{#each labels ?? [] as label (label)}
		<LabelBadge {label} {workspace} onRemove={disabled ? undefined : removeLabel} />
	{/each}
	{#if adding && !disabled}
		<div class="w-40">
			<LabelPickerDropdown
				bind:this={picker}
				bind:open={adding}
				{workspace}
				labels={existingLabels}
				picked={labels ?? []}
				onPick={addLabel}
				onUnpick={removeLabel}
				onLabelsChanged={loadExistingLabels}
				inputClass="!h-5 !min-h-0 !py-0 text-2xs"
			/>
		</div>
	{:else if !disabled}
		<Button
			variant="subtle"
			unifiedSize="xs"
			startIcon={{ icon: Tag }}
			endIcon={{ icon: Plus, props: { size: 8 } }}
			btnClasses="!gap-0.5"
			aria-label="Add label"
			onClick={startAdding}
		/>
	{/if}
</div>
