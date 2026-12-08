<script lang="ts">
	import type { Writable } from 'svelte/store'
	import { Button } from '../common'
	import TextInput from '../text_input/TextInput.svelte'
	import Toggle from '../Toggle.svelte'
	import { Plus, X } from 'lucide-svelte'

	interface Props {
		values: Writable<Record<string, any>>
		disabled?: boolean
	}

	let { values, disabled = false }: Props = $props()

	const KEY = 'trusted_keyless_storage_resources'

	type Row = { id: number; entry: string }

	let nextId = 0
	// Rows keep a stable identity while editing; `lastSynced` tells our own writes to
	// `$values[KEY]` apart from external ones (load, save, discard), which re-hydrate.
	let rows = $state<Row[]>([])
	let requireListingForAdmins = $state(false)
	let lastSynced: string | undefined = undefined

	function serialize(entries: string[], requireListing: boolean) {
		const kept = entries.map((e) => e.trim()).filter((e) => e)
		if (kept.length === 0 && !requireListing) return undefined
		return { entries: kept, require_listing_for_workspace_admins: requireListing }
	}

	function stored(v: any) {
		return serialize(
			Array.isArray(v?.entries) ? v.entries.map(String) : [],
			!!v?.require_listing_for_workspace_admins
		)
	}

	$effect(() => {
		const cur = JSON.stringify($values[KEY] ?? null)
		if (cur === lastSynced) return
		lastSynced = cur
		const v = $values[KEY]
		rows = (Array.isArray(v?.entries) ? v.entries : []).map((e: unknown) => ({
			id: nextId++,
			entry: String(e)
		}))
		requireListingForAdmins = !!v?.require_listing_for_workspace_admins
	})

	$effect(() => {
		const next = serialize(
			rows.map((r) => r.entry),
			requireListingForAdmins
		)
		if (lastSynced === undefined) return
		const nextStr = JSON.stringify(next ?? null)
		if (nextStr === JSON.stringify(stored($values[KEY]) ?? null)) return
		lastSynced = nextStr
		$values[KEY] = next
	})
</script>

<div class="flex flex-col gap-3">
	{#each rows as row, i (row.id)}
		<div class="flex items-center gap-2">
			<TextInput
				bind:value={row.entry}
				inputProps={{ placeholder: 'workspace_id:f/storage/*', 'aria-label': 'Entry', disabled }}
			/>
			<Button
				variant="subtle"
				unifiedSize="xs"
				startIcon={{ icon: X }}
				iconOnly
				{disabled}
				aria-label="Remove entry"
				onclick={() => rows.splice(i, 1)}
			/>
		</div>
	{/each}
	<div class="flex">
		<Button
			variant="default"
			unifiedSize="sm"
			startIcon={{ icon: Plus }}
			{disabled}
			onclick={() => rows.push({ id: nextId++, entry: '' })}
		>
			Add entry
		</Button>
	</div>
	<Toggle
		size="xs"
		bind:checked={requireListingForAdmins}
		{disabled}
		options={{
			right: 'Workspace admins need a listed entry too',
			rightTooltip:
				'Off: workspace admins may use any storage resource without credentials of its own in their workspace. Superadmins never need an entry.'
		}}
	/>
</div>
