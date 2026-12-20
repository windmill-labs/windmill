<script lang="ts">
	import { onMount } from 'svelte'
	import { Loader2, Search } from 'lucide-svelte'
	import TextInput from '../text_input/TextInput.svelte'

	interface Props {
		funcDesc: string
		placeholder: string
		loading: boolean
		wide: boolean
		onkeydown: (event: KeyboardEvent) => void
	}

	let { funcDesc = $bindable(), placeholder, loading, wide, onkeydown }: Props = $props()
	let input: TextInput | undefined = $state()

	export function focus() {
		input?.focus()
	}

	onMount(focus)
</script>

<div class="relative min-w-0 grow" class:basis-full={wide}>
	<TextInput
		bind:this={input}
		bind:value={funcDesc}
		class="pl-8"
		inputProps={{
			type: 'search',
			'aria-label': placeholder,
			autocomplete: 'off',
			placeholder,
			onkeydown
		}}
		size="sm"
	/>
	<div class="absolute inset-y-0 left-2 flex items-center pointer-events-none text-secondary">
		{#if loading}
			<Loader2 size={16} class="animate-spin" />
		{:else}
			<Search size={16} />
		{/if}
	</div>
</div>
