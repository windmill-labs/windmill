<script lang="ts">
	// Every label and label-group element, at /kitchen_sink/labels?workspace=<id>. They run
	// against that workspace's real labels, so saving here writes to it.
	import { page } from '$app/state'
	import { Tag } from 'lucide-svelte'
	import Button from '$lib/components/common/button/Button.svelte'
	import DarkModeToggle from '$lib/components/sidebar/DarkModeToggle.svelte'
	import LabelsInput from '$lib/components/LabelsInput.svelte'
	import InheritedLabels from '$lib/components/InheritedLabels.svelte'
	import ListFilters from '$lib/components/home/ListFilters.svelte'
	import RowLabels from '$lib/components/common/table/RowLabels.svelte'
	import ListLabelBadge from '$lib/components/common/badge/LabelBadge.svelte'
	import RunLabels from '$lib/components/runs/RunLabels.svelte'
	import LabelBadge from '$lib/components/labels/LabelBadge.svelte'
	import LabelForm from '$lib/components/labels/LabelForm.svelte'
	import LabelGroupForm from '$lib/components/labels/LabelGroupForm.svelte'
	import LabelSettings from '$lib/components/workspaceSettings/LabelSettings.svelte'
	import { labelIconClass } from '$lib/components/labels/labelColors'
	import {
		labelCache,
		labelColorOf,
		labelWithGroup,
		loadLabelRegistry
	} from '$lib/components/labels/labelStore'
	import type { Job, Label } from '$lib/gen'
	import { workspaceStore } from '$lib/stores'

	const workspace = page.url.searchParams.get('workspace') ?? $workspaceStore ?? 'acme'
	// The item rows and the settings tab read the navigation workspace.
	workspaceStore.set(workspace)

	let loading: Promise<unknown> = $state(
		loadLabelRegistry(workspace, true).then(() => resetItems())
	)
	let registry = $derived($labelCache[workspace])
	let labels = $derived(registry?.labels ?? [])
	let groups = $derived(registry?.groups ?? [])
	// The workspace's own labels, so every context shows real colors and groups.
	let sample = $derived(labels.slice(0, 5).map((l) => l.name))

	// Bumped after every save so the inline forms remount on what was saved.
	let version = $state(0)
	function saved() {
		version += 1
	}
	function reload() {
		loading = loadLabelRegistry(workspace, true)
		version += 1
	}

	let sampleItems = $derived([
		{ name: 'Send dunning emails', labels: sample.slice(0, 2) },
		{ name: 'Legacy invoice export (CSV)', labels: sample.slice(1, 4) },
		{ name: 'A new script', labels: [] as string[] }
	])
	let items: { name: string; labels: string[] }[] = $state([])
	function resetItems() {
		items = structuredClone(sampleItems)
	}
	let selectedFilter: string | undefined = $state()
	let activeRunLabel: string | null = $state(null)
	let runJob = $derived({
		id: 'kitchen-sink',
		workspace_id: workspace,
		labels: sample
	} as unknown as Job)

	let groupColored = $derived(labels.find((l) => l.group && !l.color))
	let ownColored = $derived(labels.find((l) => l.group && l.color))
	const ungroupedSample: Label = { name: 'urgent', color: 'pink' }
	const letter = (i: number) => String.fromCharCode(98 + i)
</script>

{#snippet head(id: string, title: string, file: string, note?: string)}
	<div class="flex flex-col gap-0.5 mb-3">
		<div class="flex items-baseline gap-2">
			<span
				class="text-xs font-mono font-semibold px-1.5 py-0.5 rounded bg-surface-sunken text-emphasis"
				>{id}</span
			>
			<span class="text-sm font-semibold text-emphasis">{title}</span>
		</div>
		<span class="text-2xs font-mono text-hint">{file}</span>
		{#if note}
			<span class="text-xs text-secondary max-w-prose">{note}</span>
		{/if}
	</div>
{/snippet}

{#snippet sectionTitle(n: string, title: string)}
	<h2 class="text-lg font-semibold text-emphasis border-b pb-1">{n} · {title}</h2>
{/snippet}

{#snippet context(id: string, title: string, file: string, body: import('svelte').Snippet)}
	<div class="bg-surface border rounded-md p-4">
		{@render head(id, title, file)}
		{@render body()}
	</div>
{/snippet}

<div class="min-h-screen bg-surface-secondary text-primary">
	<div class="max-w-6xl mx-auto p-6 flex flex-col gap-10">
		<header class="flex flex-wrap items-center justify-between gap-4">
			<div class="flex flex-col gap-1">
				<h1 class="text-xl font-semibold text-emphasis">Labels kitchen sink</h1>
				<p class="text-xs text-secondary">
					Workspace <code>{workspace}</code>. Every element uses its real labels, and saving writes
					to it. Another workspace: <code>?workspace=&lt;id&gt;</code>.
				</p>
			</div>
			<div class="flex items-center gap-2">
				<Button variant="default" unifiedSize="sm" onClick={reload}>Reload labels</Button>
				<DarkModeToggle forcedDarkMode={false} />
			</div>
		</header>

		{#await loading}
			<p class="text-sm text-secondary">Loading labels…</p>
		{:then}
			<section class="flex flex-col gap-4">
				{@render sectionTitle('1', 'Where labels show')}
				<p class="text-xs text-secondary max-w-prose">
					No chip has a background; the tag icon carries the label's color, or the text color when
					it has none. Hover a chip for its group.
				</p>
				<div class="grid grid-cols-1 md:grid-cols-2 gap-4">
					{#snippet homeRows()}
						<div class="flex flex-col w-full border rounded-md divide-y">
							{#each sampleItems as item (item.name)}
								<div class="flex items-center justify-between gap-4 px-3 py-2">
									<span class="text-xs font-semibold text-emphasis truncate">{item.name}</span>
									<div class="flex items-center gap-1">
										<RowLabels labels={item.labels} inherited={undefined} />
									</div>
								</div>
							{/each}
						</div>
					{/snippet}
					{@render context('1a', 'Home rows', 'common/table/RowLabels.svelte', homeRows)}

					{#snippet homeFilters()}
						<div class="flex flex-wrap gap-1">
							<ListFilters
								inline
								bind:selectedFilter
								filters={labels.map((l) => l.name)}
								queryName="label"
								color="subtle"
								iconClassOf={(l) => labelIconClass(labelColorOf($labelCache, workspace, l))}
								titleOf={(l) => `Label: ${labelWithGroup($labelCache, workspace, l)}`}
								icon={Tag}
							/>
						</div>
					{/snippet}
					{@render context(
						'1b',
						'Home filter chips (click one)',
						'home/ListFilters.svelte',
						homeFilters
					)}

					{#snippet scheduleRows()}
						<div class="flex flex-wrap gap-2 items-center">
							{#each sample as label (label)}
								<ListLabelBadge
									icon={Tag}
									iconClass={labelIconClass(labelColorOf($labelCache, workspace, label))}
									title="Label: {labelWithGroup($labelCache, workspace, label)}"
									>{label}</ListLabelBadge
								>
							{/each}
						</div>
					{/snippet}
					{@render context(
						'1c',
						'Schedules and triggers lists',
						'schedules/SchedulesList.svelte, triggers/TriggerList.svelte',
						scheduleRows
					)}

					{#snippet resourceRows()}
						<div class="flex items-center gap-0.5">
							{#each sample as label (label)}
								<LabelBadge {label} {workspace} clickable onclick={() => {}} />
							{/each}
						</div>
					{/snippet}
					{@render context(
						'1d',
						'Resources and variables lists',
						'resources/ResourcesList.svelte, variables/VariablesList.svelte',
						resourceRows
					)}

					{#snippet runRows()}
						<div class="flex flex-col gap-2">
							<RunLabels
								job={runJob}
								activeLabel={activeRunLabel}
								onFilterByLabel={(l) => (activeRunLabel = activeRunLabel == l ? null : l)}
								labelWidth={420}
							/>
							<span class="text-2xs text-hint">Click a chip to see the active filter.</span>
						</div>
					{/snippet}
					{@render context('1e', 'Runs table', 'runs/RunLabels.svelte', runRows)}

					{#snippet runDetail()}
						<div class="flex flex-wrap items-center gap-2">
							{#each sample.slice(0, 3) as label (label)}
								<LabelBadge {label} {workspace} class="px-2" />
							{/each}
							{#each sample.slice(0, 2) as label (label)}
								<LabelBadge {label} {workspace} size="large" class="px-2" />
							{/each}
						</div>
					{/snippet}
					{@render context(
						'1f',
						'Run detail badges (small, large)',
						'runs/RunBadges.svelte',
						runDetail
					)}

					{#snippet headers()}
						<div class="flex flex-col gap-2">
							<div class="flex items-center gap-2">
								<span class="text-sm font-semibold text-emphasis">Send dunning emails</span>
								<div class="flex items-center gap-0.5">
									{#each sample.slice(0, 3) as label (label)}
										<LabelBadge {label} {workspace} size="verySmall" />
									{/each}
								</div>
							</div>
							<div class="flex items-center gap-2">
								<span class="text-xs text-secondary w-24">Folders page</span>
								{#each sample.slice(0, 2) as label (label)}
									<LabelBadge {label} {workspace} />
								{/each}
							</div>
						</div>
					{/snippet}
					{@render context(
						'1g',
						'Script header, folders page',
						'SummaryPathDisplay.svelte, folders/+page.svelte',
						headers
					)}

					{#snippet inheritedRows()}
						<InheritedLabels labels={sample.slice(0, 2)} {workspace} />
					{/snippet}
					{@render context(
						'1h',
						'Inherited from the folder',
						'InheritedLabels.svelte',
						inheritedRows
					)}
				</div>
				<div class="bg-surface border rounded-md p-4">
					{@render head('1i', 'Every label, and chip states', 'labels/LabelBadge.svelte')}
					<div class="grid grid-cols-6 gap-x-4 gap-y-2 items-center text-xs">
						<span class="text-secondary">All</span>
						<div class="col-span-5 flex flex-wrap gap-1.5">
							{#each labels as l (l.name)}
								<LabelBadge label={l.name} {workspace} />
							{/each}
						</div>
						<span class="text-secondary">No color</span>
						<div class="col-span-5 flex items-center gap-1.5">
							<LabelBadge label="never-colored" {workspace} />
						</div>
						<span class="text-secondary">Removable</span>
						<div class="col-span-5 flex items-center gap-1.5">
							{#each sample.slice(0, 2) as label (label)}
								<LabelBadge {label} {workspace} onRemove={() => {}} />
							{/each}
						</div>
						<span class="text-secondary">Clickable (hover it)</span>
						<div class="col-span-5 flex items-center gap-1.5">
							{#if sample[0]}
								<LabelBadge label={sample[0]} {workspace} clickable onclick={() => {}} />
							{/if}
						</div>
					</div>
				</div>
			</section>

			<section class="flex flex-col gap-4">
				<div class="flex items-center justify-between">
					{@render sectionTitle('2', 'Picker on an item')}
					<Button variant="subtle" unifiedSize="xs" onClick={resetItems}>Reset items</Button>
				</div>
				<div class="bg-surface border rounded-md p-4">
					{@render head(
						'2a–2c',
						'Labels input and picker',
						'LabelsInput.svelte → labels/LabelPickerDropdown.svelte',
						'Click the tag button. Every label is listed by group, ticked when the item has it. A click ticks or unticks it and the dropdown stays open; ticking a label of a group moves the tick off the group’s other one.'
					)}
					<div class="flex flex-col gap-4">
						{#each items as item, i (i)}
							<div class="flex flex-col gap-1">
								<div class="flex items-center gap-3">
									<span
										class="text-xs font-mono font-semibold px-1.5 py-0.5 rounded bg-surface-sunken text-emphasis"
										>2{letter(i - 1)}</span
									>
									<span class="text-xs font-semibold text-emphasis w-48 truncate">{item.name}</span>
									<LabelsInput bind:labels={item.labels} {workspace} />
								</div>
								<code class="text-2xs text-hint pl-10">labels: {JSON.stringify(item.labels)}</code>
							</div>
						{/each}
					</div>
				</div>
			</section>

			{#key version}
				<section class="flex flex-col gap-4">
					{@render sectionTitle('3', 'Label form')}
					<div class="flex flex-wrap gap-4 items-start">
						<div class="bg-surface border rounded-md p-4 w-80">
							{@render head('3a', 'New label (settings dropdown)', 'labels/LabelForm.svelte')}
							<LabelForm {workspace} onSaved={saved} />
						</div>
						<div class="bg-surface border rounded-md p-4">
							{@render head('3b', 'New label, inside the picker', 'labels/LabelForm.svelte')}
							<div class="w-64 p-3 border rounded-md bg-surface-tertiary">
								<LabelForm {workspace} initialName="qa" onBack={() => {}} onSaved={saved} />
							</div>
						</div>
						{#if groupColored}
							<div class="bg-surface border rounded-md p-4 w-80">
								{@render head(
									'3c',
									`Edit ${groupColored.name}: grouped, group's color`,
									'labels/LabelForm.svelte'
								)}
								<LabelForm {workspace} existing={groupColored} onSaved={saved} />
							</div>
						{/if}
						{#if ownColored}
							<div class="bg-surface border rounded-md p-4 w-80">
								{@render head(
									'3d',
									`Edit ${ownColored.name}: grouped, own color`,
									'labels/LabelForm.svelte'
								)}
								<LabelForm {workspace} existing={ownColored} onSaved={saved} />
							</div>
						{/if}
						<div class="bg-surface border rounded-md p-4 w-80">
							{@render head(
								'3e',
								'Edit an ungrouped label (sample, urgent)',
								'labels/LabelForm.svelte',
								'Saving creates urgent in the workspace.'
							)}
							<LabelForm {workspace} existing={ungroupedSample} onSaved={saved} />
						</div>
					</div>
				</section>

				<section class="flex flex-col gap-4">
					{@render sectionTitle('4', 'Group form (settings dropdowns)')}
					<div class="flex flex-wrap gap-4 items-start">
						<div class="bg-surface border rounded-md p-4">
							{@render head(
								'4a',
								'New group',
								'labels/LabelGroupForm.svelte',
								'What New group opens. Creating writes to the workspace.'
							)}
							<div class="w-80">
								<LabelGroupForm {workspace} onDone={saved} />
							</div>
						</div>
						{#each groups as group, i (group.name)}
							<div class="bg-surface border rounded-md p-4">
								{@render head(
									`4${letter(i + 1)}`,
									`Edit ${group.name}`,
									'labels/LabelGroupForm.svelte',
									i === 0 ? 'Delete group asks once, then deletes for real.' : undefined
								)}
								<div class="w-80">
									<LabelGroupForm {workspace} existing={group} onDone={saved} />
								</div>
							</div>
						{/each}
					</div>
				</section>
			{/key}

			<section class="flex flex-col gap-4">
				{@render sectionTitle('5', 'Settings tab')}
				<div class="bg-surface border rounded-md p-6 max-w-3xl">
					{@render head(
						'5',
						'Workspace settings → Labels',
						'workspaceSettings/LabelSettings.svelte'
					)}
					<LabelSettings />
				</div>
			</section>
		{:catch err}
			<p class="text-sm text-red-600">
				Could not load the labels of {workspace}: {err}. Log in to the app at this address, then
				reload.
			</p>
		{/await}
	</div>
</div>
