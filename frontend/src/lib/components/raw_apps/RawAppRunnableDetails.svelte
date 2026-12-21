<script lang="ts">
	import { Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import { forbiddenIds } from '$lib/components/flows/idUtils'
	import type { Runnable } from './utils'

	interface Props {
		runnables: Record<string, Runnable>
		onSave: (id: string, newId: string, name: string) => void
	}

	let { runnables, onSave }: Props = $props()
	let editing = $state(false)
	let id = $state('')
	let newId = $state('')
	let displayName = $state('')

	export function open(key: string) {
		id = key
		newId = key
		const name = runnables[key]?.name
		displayName = name && name !== key ? name : ''
		editing = true
	}

	const error = $derived.by(() => {
		if (newId === id) return
		if (!/^[a-zA-Z_][a-zA-Z0-9_]*$/.test(newId)) {
			return 'Start with a letter or underscore and use only letters, numbers and underscores.'
		}
		if (newId in runnables) return 'This function ID is already in use.'
		if (forbiddenIds.includes(newId)) return 'This name is reserved.'
	})

	function save() {
		if (error || !runnables[id]) return
		onSave(id, newId, displayName.trim() || newId)
		editing = false
	}
</script>

{#if editing}
	<Modal title="Edit function details" bind:open={editing} on:confirmed={save}>
		<div class="flex w-full flex-col gap-4 text-xs">
			<div class="flex flex-col gap-1">
				<label for="app-function-id">Function ID</label>
				<TextInput
					inputProps={{ id: 'app-function-id', spellcheck: false }}
					bind:value={newId}
					error={!!error}
				/>
				{#if error}
					<span class="text-red-600 dark:text-red-400" role="alert">{error}</span>
				{:else if id !== newId}
					<p class="text-secondary break-words">
						Update calls to <strong>backend.{id}</strong> in your code to use
						<strong>backend.{newId}</strong>.
					</p>
				{:else}
					<p class="text-secondary break-words">Use backend.{id} in your frontend code.</p>
				{/if}
			</div>
			<div class="flex flex-col gap-1">
				<label for="app-function-display-name">Display name</label>
				<TextInput
					inputProps={{ id: 'app-function-display-name', placeholder: newId }}
					bind:value={displayName}
				/>
				<p class="text-secondary">Optional. Changing this label keeps the same function ID.</p>
			</div>
		</div>
		{#snippet actions()}
			<Button variant="accent" disabled={!!error} onclick={save}>Save</Button>
		{/snippet}
	</Modal>
{/if}
