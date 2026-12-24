<script lang="ts">
	import type { SupportedLanguage } from '$lib/common'
	import StepPickerRow from './StepPickerRow.svelte'
	import LanguageIcon from '$lib/components/common/languageIcons/LanguageIcon.svelte'
	import { sendUserToast } from '$lib/toast'
	import { createEventDispatcher } from 'svelte'

	interface Props {
		label: string
		card?: boolean
		appMode?: boolean
		kind?: string
		lang: SupportedLanguage | 'docker' | 'javascript' | 'claudesandbox' | 'pisandbox'
		selected?: boolean
		eeRestricted: boolean
		enterpriseLangs?: string[]
	}

	let {
		label,
		card = false,
		appMode = false,
		kind = 'script',
		lang,
		selected = false,
		eeRestricted,
		enterpriseLangs = []
	}: Props = $props()

	const dispatch = createEventDispatcher()
	const previewKind = $derived.by(() => {
		if (kind === 'approval') return 'Suspend template'
		if (kind === 'trigger') return 'New trigger script'
		if (lang === 'claudesandbox' || lang === 'pisandbox') return 'AI Sandbox'
		return 'New script'
	})
	const description = $derived.by(() => {
		if (eeRestricted) return 'This language requires Windmill Enterprise Edition.'
		if (appMode) return `Write a ${label} script and call it from your app’s frontend.`
		if (lang === 'claudesandbox' || lang === 'pisandbox')
			return `Run ${label} in a sandbox with the files and instructions you provide.`
		switch (kind) {
			case 'trigger':
				return `Run this ${label} script first to check for new items on a schedule.`
			case 'approval':
				return 'Customize this script to send its resume URL to a person or another system. The flow is suspended until it is resumed.'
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
	title={`${label} · ${previewKind}`}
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
