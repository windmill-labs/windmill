<script lang="ts">
	// DEV-ONLY design exploration for the inputs part of the flow editor's test panel.
	// Not linked anywhere; open at /dev/flow-test-inputs. History, saved inputs and trigger
	// captures are mock data: only the form and the JSON editor are the real components.
	import { Button } from '$lib/components/common'
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import JsonInputs from '$lib/components/JsonInputs.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import { argsToJsonPayload } from '$lib/schema'
	import type { Schema } from '$lib/common'
	import { workspaceStore } from '$lib/stores'
	import { Braces, ChevronDown, History, Play, Plus, Save, ScanLine, Undo2, X } from 'lucide-svelte'

	const schema: Schema = {
		$schema: 'https://json-schema.org/draft/2020-12/schema',
		type: 'object',
		properties: {
			customer_id: { type: 'string', description: 'Stripe customer id' },
			amount: { type: 'number', default: 100 },
			currency: { type: 'string', enum: ['eur', 'usd', 'gbp'], default: 'eur' },
			notify: { type: 'boolean', default: true }
		},
		required: ['customer_id', 'amount'],
		order: ['customer_id', 'amount', 'currency', 'notify']
	}

	type Source = 'history' | 'saved' | 'captures'
	type Entry = { source: Source; label: string; detail: string; args: Record<string, any> }
	const entries: Entry[] = [
		{
			source: 'history',
			label: 'Run 2 min ago',
			detail: 'cus_9s8f · 250 eur',
			args: { customer_id: 'cus_9s8f', amount: 250, currency: 'eur', notify: true }
		},
		{
			source: 'history',
			label: 'Run 1 h ago',
			detail: 'cus_12ab · 40 usd',
			args: { customer_id: 'cus_12ab', amount: 40, currency: 'usd', notify: false }
		},
		{
			source: 'saved',
			label: 'Large refund',
			detail: 'cus_test · 5000 gbp',
			args: { customer_id: 'cus_test', amount: 5000, currency: 'gbp', notify: true }
		},
		{
			source: 'captures',
			label: 'Webhook, yesterday',
			detail: 'cus_hook · 12 eur',
			args: { customer_id: 'cus_hook', amount: 12, currency: 'eur', notify: true }
		}
	]
	const sourceLabel: Record<Source, string> = {
		history: 'History',
		saved: 'Saved inputs',
		captures: 'Trigger captures'
	}
	const sourceIcon: Record<Source, any> = { history: History, saved: Save, captures: ScanLine }

	// One args object and one "filled from" marker per proposal, so they don't leak into
	// each other while comparing.
	let args = $state<Record<string, Record<string, any>>>({ a: {}, b: {}, c: {}, d: {} })
	let filledFrom = $state<
		Record<string, { entry: Entry; previous: Record<string, any> } | undefined>
	>({})
	let mode = $state<Record<string, string>>({ a: 'form', b: 'form', c: 'form', d: 'form' })
	let formKey = $state<Record<string, number>>({ a: 0, b: 0, c: 0, d: 0 })

	function fill(id: string, entry: Entry) {
		filledFrom[id] = { entry, previous: $state.snapshot(args[id]) }
		args[id] = structuredClone(entry.args)
		formKey[id]++
	}
	function undoFill(id: string) {
		const f = filledFrom[id]
		if (!f) return
		args[id] = f.previous
		filledFrom[id] = undefined
		formKey[id]++
	}
</script>

{#snippet testButton()}
	<div class="flex justify-center pb-4">
		<Button
			variant="accent"
			unifiedSize="md"
			startIcon={{ icon: Play }}
			btnClasses="w-full max-w-lg"
		>
			Test flow
		</Button>
	</div>
{/snippet}

{#snippet statusPlaceholder()}
	<div class="border-t pt-6 pb-2 text-center text-xs italic text-secondary">
		Flow status will display here
	</div>
{/snippet}

{#snippet form(id: string)}
	{#if mode[id] === 'json'}
		<div class="h-48">
			<JsonInputs
				initialCode={argsToJsonPayload(schema, args[id])}
				updateOnBlur={false}
				on:select={(e) => {
					if (e.detail) args[id] = e.detail
				}}
			/>
		</div>
	{:else}
		{#key formKey[id]}
			<SchemaForm
				noVariablePicker
				compact
				workspace={$workspaceStore}
				{schema}
				bind:args={args[id]}
			/>
		{/key}
	{/if}
{/snippet}

{#snippet filledBanner(id: string)}
	{@const f = filledFrom[id]}
	{#if f}
		{@const Icon = sourceIcon[f.entry.source]}
		<div class="mb-2 flex items-center gap-2 rounded-md bg-surface-secondary px-2 py-1 text-xs">
			<Icon size={12} class="text-secondary" />
			<span class="text-primary">
				Filled from {sourceLabel[f.entry.source].toLowerCase()}: <b>{f.entry.label}</b>
			</span>
			<div class="grow"></div>
			<Button
				variant="subtle"
				unifiedSize="xs"
				startIcon={{ icon: Undo2 }}
				onClick={() => undoFill(id)}
			>
				Undo
			</Button>
		</div>
	{/if}
{/snippet}

{#snippet formJsonSwitch(id: string)}
	<ToggleButtonGroup bind:selected={mode[id]} noWFull>
		{#snippet children({ item })}
			<ToggleButton value="form" label="Form" {item} small />
			<ToggleButton value="json" label="JSON" icon={Braces} {item} small />
		{/snippet}
	</ToggleButtonGroup>
{/snippet}

{#snippet panel(title: string, pitch: string, body: import('svelte').Snippet)}
	<section class="flex flex-col gap-2">
		<div>
			<h2 class="text-sm font-semibold text-emphasis">{title}</h2>
			<p class="text-xs text-secondary max-w-2xl">{pitch}</p>
		</div>
		<div class="rounded-lg border bg-surface-primary p-4 shadow-sm">
			{@render testButton()}
			{@render body()}
			{@render statusPlaceholder()}
		</div>
	</section>
{/snippet}

<div class="mx-auto flex max-w-4xl flex-col gap-10 px-4 py-8">
	<header>
		<h1 class="text-lg font-semibold text-emphasis">Flow test panel: inputs</h1>
		<p class="text-xs text-secondary">
			Proposals for the inputs above the Test flow button's results. The form takes its own height
			in all of them; no fixed 40vh block and no floating History / Saved / Captures strip.
		</p>
	</header>

	<h2 class="text-xs font-semibold uppercase text-secondary">Flow without inputs</h2>

	{#snippet emptyCard()}
		<div class="mb-4 rounded-md border bg-surface-tertiary px-4 py-3">
			<div class="text-xs font-semibold text-emphasis">This flow has no inputs</div>
			<div class="text-xs text-secondary">Add inputs in the flow's Input step.</div>
		</div>
	{/snippet}
	{@render panel(
		'E1. Simple card (implemented)',
		'One card, no JSON toggle, no history / saved picker: nothing to fill.',
		emptyCard
	)}

	{#snippet emptyLine()}
		<p class="mb-4 text-xs text-secondary">No inputs: the flow runs without arguments.</p>
	{/snippet}
	{@render panel('E2. One line', 'Lightest option: a single sentence, no box.', emptyLine)}

	{#snippet emptyWithAction()}
		<div
			class="mb-4 flex items-center justify-between gap-4 rounded-md border bg-surface-tertiary px-4 py-3"
		>
			<div>
				<div class="text-xs font-semibold text-emphasis">This flow has no inputs</div>
				<div class="text-xs text-secondary">It runs without arguments.</div>
			</div>
			<Button variant="default" unifiedSize="sm" startIcon={{ icon: Plus }}>Add an input</Button>
		</div>
	{/snippet}
	{@render panel(
		'E3. Card with an action',
		'Same card, with a button that closes the test panel and opens the Input step.',
		emptyWithAction
	)}

	<h2 class="mt-6 text-xs font-semibold uppercase text-secondary">Flow with inputs</h2>

	{#snippet plain()}
		<div class="pb-4">
			<div class="flex justify-end pb-1">{@render formJsonSwitch('a')}</div>
			{@render form('a')}
		</div>
	{/snippet}
	{@render panel(
		'A. Form only (implemented)',
		'What the branch ships today: the form at its natural height and a Form / JSON switch. History, saved inputs and captures are not reachable from the test panel.',
		plain
	)}

	{#snippet fillMenu()}
		<div class="pb-4">
			<div class="flex items-center justify-between pb-2">
				<span class="text-xs font-semibold text-emphasis">Inputs</span>
				<div class="flex items-center gap-2">
					<DropdownV2
						items={entries.map((e) => ({
							displayName: `${sourceLabel[e.source]}: ${e.label}`,
							description: e.detail,
							icon: sourceIcon[e.source],
							action: () => fill('b', e)
						}))}
					>
						{#snippet buttonReplacement()}
							<Button
								nonCaptureEvent
								variant="subtle"
								unifiedSize="sm"
								endIcon={{ icon: ChevronDown }}
							>
								Fill from
							</Button>
						{/snippet}
					</DropdownV2>
					{@render formJsonSwitch('b')}
				</div>
			</div>
			{@render filledBanner('b')}
			{@render form('b')}
		</div>
	{/snippet}
	{@render panel(
		'B. "Fill from" menu',
		'One menu in the header lists recent runs, saved inputs and captures. Picking one fills the form and leaves an Undo line, which replaces the old "Using historic input arguments" badge.',
		fillMenu
	)}

	{#snippet tabs()}
		<div class="pb-4">
			<div class="pb-2">
				<ToggleButtonGroup bind:selected={mode['c']} noWFull>
					{#snippet children({ item })}
						<ToggleButton value="form" label="Form" {item} small />
						<ToggleButton value="json" label="JSON" icon={Braces} {item} small />
						<ToggleButton value="history" label="History" icon={History} {item} small />
						<ToggleButton value="saved" label="Saved" icon={Save} {item} small />
						<ToggleButton value="captures" label="Captures" icon={ScanLine} {item} small />
					{/snippet}
				</ToggleButtonGroup>
			</div>
			{#if mode['c'] === 'form' || mode['c'] === 'json'}
				{@render filledBanner('c')}
				{@render form('c')}
			{:else}
				<div class="flex flex-col divide-y rounded-md border">
					{#each entries.filter((e) => e.source === mode['c']) as e (e.label)}
						<Button
							variant="subtle"
							unifiedSize="md"
							btnClasses="justify-between rounded-none"
							onClick={() => {
								fill('c', e)
								mode['c'] = 'form'
							}}
						>
							<span class="text-emphasis">{e.label}</span>
							<span class="text-secondary font-normal">{e.detail}</span>
						</Button>
					{/each}
				</div>
			{/if}
		</div>
	{/snippet}
	{@render panel(
		'C. Sources as tabs',
		'Form, JSON, History, Saved and Captures share one switch above the form. A source tab shows its list in place of the form; picking a row fills the form and switches back to it.',
		tabs
	)}

	{#snippet chips()}
		<div class="pb-4">
			<div class="flex justify-end pb-1">
				<Button
					variant="subtle"
					unifiedSize="xs"
					startIcon={{ icon: mode['d'] === 'json' ? X : Braces }}
					onClick={() => (mode['d'] = mode['d'] === 'json' ? 'form' : 'json')}
				>
					{mode['d'] === 'json' ? 'Close JSON' : 'Edit as JSON'}
				</Button>
			</div>
			{@render filledBanner('d')}
			{@render form('d')}
			<div class="flex flex-wrap items-center gap-1 pt-3">
				<span class="pr-1 text-2xs text-secondary">Reuse</span>
				{#each entries as e (e.label)}
					<Button
						variant="default"
						unifiedSize="xs"
						startIcon={{ icon: sourceIcon[e.source] }}
						title={`${sourceLabel[e.source]}: ${e.detail}`}
						onClick={() => fill('d', e)}
					>
						{e.label}
					</Button>
				{/each}
			</div>
		</div>
	{/snippet}
	{@render panel(
		'D. Reuse chips under the form',
		'The two latest runs and the saved inputs as one-click chips below the form. Nothing to open; JSON becomes a small "Edit as JSON" action.',
		chips
	)}
</div>
