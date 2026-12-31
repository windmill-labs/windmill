<script lang="ts">
	import { untrack } from 'svelte'
	import { ArrowRight } from 'lucide-svelte'
	import { Button } from './common'
	import TextInput from './text_input/TextInput.svelte'
	import { forbiddenIds } from './flows/idUtils'
	import { slide } from 'svelte/transition'

	interface Props {
		initialId: string
		reservedIds?: string[]
		reservedPrefixes?: string[]
		label?: string
		value?: any
		buttonText?: string
		btnClasses?: string
		acceptUnderScores?: boolean
		onSave: ({ oldId, newId }: { oldId: string; newId: string }) => void
		onClose?: () => void
	}

	let {
		initialId,
		reservedIds = [],
		reservedPrefixes = [],
		label = 'Component ID',
		value = $bindable(initialId),
		buttonText = '',
		btnClasses = '',
		acceptUnderScores = false,
		onSave,
		onClose
	}: Props = $props()

	const regex = untrack(() => acceptUnderScores)
		? /^[a-zA-Z][a-zA-Z0-9_]*$/
		: /^[a-zA-Z][a-zA-Z0-9]*$/

	function validateId(id: string, reservedIds: string[], reservedPrefixes: string[]): string {
		if (id == initialId) return ''
		if (!regex.test(id))
			return 'The ID must include only letters and numbers and start with a letter'
		if (forbiddenIds.includes(id)) return 'This ID is reserved'
		if (reservedPrefixes.some((prefix) => id.startsWith(prefix)))
			return 'This ID uses a reserved prefix'
		if (reservedIds.some((rid) => rid === id)) return 'This ID is already in use'
		return ''
	}

	let error = $derived(validateId(value, reservedIds, reservedPrefixes))

	let input: TextInput | undefined = $state(undefined)

	$effect(() => {
		input?.focus()
	})
</script>

<label class="flex flex-col gap-1">
	{#if label != ''}
		<span class="text-xs font-semibold text-emphasis">{label}</span>
	{/if}
	<div class="flex w-full items-center gap-1">
		<TextInput
			bind:this={input}
			bind:value
			class="grow"
			error={error != ''}
			inputProps={{
				onclick: (e) => e.stopPropagation(),
				onkeypress: (e) => e.stopPropagation(),
				onkeydown: (e) => {
					e.stopPropagation()
					if (e.key === 'Enter' && error === '' && value !== initialId) {
						onSave({ oldId: initialId, newId: value })
					} else if (e.key == 'Escape') {
						onClose?.()
					}
				}
			}}
		/>
		<Button
			unifiedSize="md"
			variant="accent"
			buttonType="button"
			{btnClasses}
			aria-label="Save ID"
			iconOnly={buttonText == ''}
			endIcon={{ icon: ArrowRight }}
			disabled={error != '' || value === initialId}
			onclick={() => {
				onSave({ oldId: initialId, newId: value })
			}}
		>
			{buttonText}
		</Button>
	</div>
	{#if error != ''}
		<div transition:slide|local={{ duration: 100 }} class="w-full text-2xs text-red-500">
			{error}
		</div>
	{/if}
</label>
