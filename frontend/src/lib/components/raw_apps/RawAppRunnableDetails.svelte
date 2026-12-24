<script lang="ts">
	import { Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import Modal from '$lib/components/common/modal/Modal.svelte'
	import { forbiddenIds } from '$lib/components/flows/idUtils'
	import type { Runnable } from './utils'
	import { tick } from 'svelte'

	interface Props {
		runnables: Record<string, Runnable>
		onSave: (id: string, newId: string, name: string) => void
	}

	let { runnables, onSave }: Props = $props()
	let editing = $state(false)
	let id = $state('')
	let newId = $state('')
	let displayName = $state('')
	let idInput = $state<TextInput>()
	let fields = $state<HTMLElement>()
	let returnFocus: HTMLElement | undefined
	let takingFocus = false

	export async function open(key: string) {
		id = key
		newId = key
		const name = runnables[key]?.name
		displayName = name && name !== key ? name : ''
		editing = true
		returnFocus = undefined
		await tick()
		focusId()
	}

	function focusId() {
		takingFocus = true
		idInput?.focus()
		idInput?.select()
		takingFocus = false
	}

	// The menu that opens this dialog closes after it, then focuses its trigger. Until then the
	// menu traps focus: `takingFocus` keeps two traps from calling each other forever.
	function holdFocus(event: FocusEvent) {
		const target = event.target
		if (!editing || takingFocus || !(target instanceof HTMLElement)) return
		if (target.closest('[role="menu"]')) return
		if (fields?.closest('[role="dialog"]')?.contains(target)) return
		returnFocus ??= target
		focusId()
	}

	async function close() {
		editing = false
		await tick()
		// A rename replaces the trigger along with everything keyed by the function's ID.
		const target = returnFocus?.isConnected
			? returnFocus
			: document.querySelector<HTMLElement>(`#app-editor-runnable-panel [id="${newId}"]`)
		target?.focus()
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
		close()
	}
</script>

<svelte:document onfocusin={holdFocus} />

{#if editing}
	<Modal
		title="Edit function details"
		bind:open={() => editing, (open) => !open && close()}
		on:confirmed={save}
	>
		<div bind:this={fields} class="flex w-full flex-col gap-4 text-xs">
			<div class="flex flex-col gap-1">
				<label for="app-function-id">Function ID</label>
				<TextInput
					bind:this={idInput}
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
