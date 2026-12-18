<script lang="ts">
	import { Button } from '$lib/components/common'
	import TextInput from '$lib/components/text_input/TextInput.svelte'
	import ToggleButton from '$lib/components/common/toggleButton-v2/ToggleButton.svelte'
	import ToggleButtonGroup from '$lib/components/common/toggleButton-v2/ToggleButtonGroup.svelte'
	import Popover from '$lib/components/meltComponents/Popover.svelte'
	import type { HubScriptKind } from '$lib/gen'
	import { hubBaseUrlStore } from '$lib/stores'
	import { ExternalLink, Sparkles } from 'lucide-svelte'

	type Language = 'bun' | 'python3'
	const names = { bun: 'TypeScript', python3: 'Python' }
	const kinds = {
		script: 'step',
		approval: 'approval step',
		failure: 'error handler',
		trigger: 'trigger'
	}

	let {
		suggest,
		integration,
		query,
		kind,
		aiLanguages,
		onGenerate
	}: {
		suggest: boolean
		integration?: string
		query: string
		kind: HubScriptKind
		aiLanguages: Language[]
		onGenerate: (language: Language, instructions: string) => void
	} = $props()

	const id = $props.id()
	let description = $state('')
	let language = $derived(aiLanguages[0])

	function submit(close: () => void) {
		const request = description.trim()
		if (!request || !aiLanguages.includes(language)) return
		const app = integration ? ` using ${integration}` : ''
		close()
		onGenerate(language, `Implement this ${kinds[kind]} in ${names[language]}${app}.\n\n${request}`)
	}
</script>

{#if suggest || aiLanguages.length}
	<div
		class="flex flex-wrap items-center gap-x-1 px-3 py-2 text-xs text-hint [container-type:inline-size]"
	>
		<span
			class={suggest && aiLanguages.length ? 'hidden [@container(min-width:21rem)]:inline' : ''}
		>
			Can’t find it?
		</span>
		{#if suggest}
			<Button
				variant="subtle"
				unifiedSize="sm"
				btnClasses="px-1 gap-1 font-normal"
				href={`${$hubBaseUrlStore}?suggest_script=true`}
				target="_blank"
				endIcon={{ icon: ExternalLink, props: { size: 12 } }}
			>
				Suggest a script
			</Button>
		{/if}
		{#if aiLanguages.length}
			{#if suggest}<span>or</span>{/if}
			<!-- Scheduled Poll uses clickOutside, which recognizes dropdown-portal as nested content. -->
			<Popover
				placement="top-end"
				triggerAttrs={{ 'aria-label': 'Ask AI to write it' }}
				class="flex items-center gap-1 h-7 rounded px-1 text-xs text-ai font-normal hover:bg-surface-hover"
				contentClasses="dropdown-portal w-80 max-w-[calc(100vw-2rem)] bg-surface p-3"
				openFocus={() => document.getElementById(id)}
				on:openChange={(e) => {
					if (e.detail) description = query
				}}
			>
				{#snippet trigger()}
					<Sparkles size={13} /> Ask AI to write it
				{/snippet}
				{#snippet content({ close })}
					<div
						class="flex flex-col gap-3"
						role="none"
						onkeydowncapture={(event) => {
							if (event.key !== 'Escape') return
							event.preventDefault()
							event.stopPropagation()
							close()
						}}
					>
						<label class="flex flex-col gap-2 text-xs text-emphasis">
							What should the script do?
							<TextInput
								underlyingInputEl="textarea"
								bind:value={description}
								class="min-h-20 resize-none"
								autosizeParams={{ maxHeight: '144px' }}
								inputProps={{
									id,
									placeholder: integration
										? `Describe what to do with ${integration}…`
										: 'Describe the step…',
									onkeydown: (event) => {
										if (event.key !== 'Enter' || event.shiftKey || event.isComposing) return
										event.preventDefault()
										event.stopPropagation()
										submit(close)
									}
								}}
							/>
						</label>
						<div class="flex items-center justify-between gap-1">
							{#if aiLanguages.length > 1}
								<ToggleButtonGroup
									noWFull
									selected={language}
									onSelected={(value) => (language = value)}
								>
									{#snippet children({ item })}
										{#each aiLanguages as lang (lang)}
											<ToggleButton size="xs" value={lang} label={names[lang]} {item} />
										{/each}
									{/snippet}
								</ToggleButtonGroup>
							{:else}
								<span class="text-xs text-secondary">{names[language]}</span>
							{/if}
							<Button
								variant="accent"
								unifiedSize="sm"
								disabled={!description.trim()}
								onClick={() => submit(close)}
							>
								Send to AI
							</Button>
						</div>
					</div>
				{/snippet}
			</Popover>
		{/if}
	</div>
{/if}
