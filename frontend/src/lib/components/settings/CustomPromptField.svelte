<script lang="ts">
	import TextInput from '../text_input/TextInput.svelte'

	interface Props {
		prompt: string
		disabled?: boolean
		maxLength?: number
		placeholder?: string
		label?: string
		rows?: number
	}

	let {
		prompt = $bindable(),
		disabled = false,
		maxLength = 5000,
		placeholder = 'Enter custom instructions for the AI chat',
		label = 'Custom system prompt',
		rows = 4
	}: Props = $props()
</script>

<div class="flex flex-col gap-1">
	<TextInput
		bind:value={prompt}
		underlyingInputEl="textarea"
		inputProps={{
			placeholder,
			rows,
			maxlength: maxLength,
			disabled,
			'aria-label': label
		}}
		autosizeParams={{ maxHeight: 160 }}
		class="min-h-12 resize-y"
		size="sm"
	/>
	<span class="self-end text-2xs text-hint">
		{prompt.length}/{maxLength} characters
	</span>
</div>
