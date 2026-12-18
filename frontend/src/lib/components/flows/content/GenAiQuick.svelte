<script lang="ts">
	import { createEventDispatcher } from 'svelte'
	import { Wand2 } from 'lucide-svelte'
	import StepPickerRow from '../pickers/StepPickerRow.svelte'

	interface Props {
		funcDesc: string
		selected: boolean
		lang: string
	}

	let { funcDesc, selected, lang }: Props = $props()
	const dispatch = createEventDispatcher()
</script>

<StepPickerRow
	value={lang}
	label={`Generate "${funcDesc}" in ${lang}`}
	title="Generate a {lang} script"
	description="Windmill AI uses your search text as instructions to write a {lang} script for this flow."
	secondary
	{selected}
	icon={{ icon: Wand2, classes: 'text-ai' }}
	onSelect={() => dispatch('click')}
/>
