<script lang="ts">
	import type { SupportedLanguage } from '$lib/common'
	import StepPickerRow from './StepPickerRow.svelte'
	import LanguageIcon from '$lib/components/common/languageIcons/LanguageIcon.svelte'
	import { sendUserToast } from '$lib/toast'
	import { createEventDispatcher } from 'svelte'

	interface Props {
		label: string
		card?: boolean
		kind?: string
		lang: SupportedLanguage | 'docker' | 'javascript' | 'claudesandbox' | 'pisandbox'
		selected?: boolean
		eeRestricted: boolean
		enterpriseLangs?: string[]
	}

	let {
		label,
		card = false,
		kind = 'script',
		lang,
		selected = false,
		eeRestricted,
		enterpriseLangs = []
	}: Props = $props()

	const dispatch = createEventDispatcher()
	const description = $derived.by(() => {
		if (eeRestricted) return 'This language requires Windmill Enterprise Edition.'
		if (lang === 'claudesandbox' || lang === 'pisandbox')
			return `Run ${label} in a sandbox with the files and instructions you provide.`
		switch (kind) {
			case 'trigger':
				return `Run this ${label} script first to check for new items on a schedule.`
			case 'approval':
				return `Write a ${label} script to request approval or input before the flow continues.`
			case 'preprocessor':
				return `Use ${label} to transform incoming data before the flow starts.`
			case 'failure':
				return `Run a ${label} script when the flow fails, for example to send an alert.`
		}
		return `Write ${label} directly in this flow. Pass in flow inputs or earlier results and use the output in later steps.`
	})

	function click() {
		if (eeRestricted) {
			sendUserToast(
				`The languages ${enterpriseLangs.join(', ')} are only available on the enterprise edition`,
				true
			)
			return
		}
		dispatch('click')
	}
</script>

<StepPickerRow
	id={`flow-editor-new-${lang}`}
	value={lang}
	label={card && lang === 'bun' ? 'TypeScript' : label}
	title={`${label} · ${kind === 'trigger' ? 'New trigger script' : lang === 'claudesandbox' || lang === 'pisandbox' ? 'AI Sandbox' : 'New script'}`}
	{description}
	{card}
	{selected}
	muted={eeRestricted}
	hint={eeRestricted ? '(EE)' : undefined}
	onSelect={click}
>
	{#snippet leading()}
		<LanguageIcon lang={lang === 'docker' ? 'bash' : lang} width={16} height={16} />
	{/snippet}
</StepPickerRow>
