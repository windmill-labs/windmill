<script lang="ts">
	import { Loader2 } from 'lucide-svelte'
	import PanelSection, {
		SUBTLE_PANEL_TITLE
	} from '../apps/editor/settingsPanel/common/PanelSection.svelte'
	import TextInput from '../text_input/TextInput.svelte'

	export type Modules = {
		installed: Record<string, string>
		discovered: {
			direct: string[]
			indirect: string[]
			dev: string[]
		}
	}

	let props = $props<{
		modules: Modules | undefined
	}>()

	let search = $state('')

	const filteredModules = $derived({
		direct: search
			? (props.modules?.discovered?.direct?.filter((mod) =>
					mod.toLowerCase().includes(search.toLowerCase())
				) ?? [])
			: (props.modules?.discovered?.direct ?? []),
		indirect: search
			? (props.modules?.discovered?.indirect?.filter((mod) =>
					mod.toLowerCase().includes(search.toLowerCase())
				) ?? [])
			: (props.modules?.discovered?.indirect ?? []),
		dev: search
			? (props.modules?.discovered?.dev?.filter((mod) =>
					mod.toLowerCase().includes(search.toLowerCase())
				) ?? [])
			: (props.modules?.discovered?.dev ?? [])
	})
</script>

<PanelSection
	size="xs"
	titleClass={SUBTLE_PANEL_TITLE}
	fullHeight={false}
	title="Frontend packages ({Object.keys(props.modules?.installed ?? {}).length})"
	id="app-editor-frontend-panel-modules"
>
	<TextInput
		class="w-full"
		inputProps={{ placeholder: 'Search packages', 'aria-label': 'Search packages' }}
		size="sm"
		bind:value={search}
	/>
	<div class="flex flex-col gap-4 w-full">
		{#each ['direct', 'indirect', 'dev'] as type (type)}
			{@const typeModules = filteredModules[type]}
			{#if typeModules.length > 0}
				<div class="flex flex-col gap-1">
					<div class="text-xs text-secondary capitalize">{type} ({typeModules.length})</div>
					{#each typeModules as mod (mod)}
						<div class="text-xs text-primary flex items-center justify-between gap-2">
							<span class="truncate" title={mod}>{mod}</span>
							{#if props.modules?.installed?.[mod]}
								<span class="shrink-0 text-secondary">{props.modules.installed[mod]}</span>
							{:else}
								<Loader2 class="w-4 h-4 animate-spin text-tertiary" />
							{/if}
						</div>
					{/each}
				</div>
			{/if}
		{/each}
		{#if filteredModules.direct.length === 0 && filteredModules.indirect.length === 0 && filteredModules.dev.length === 0}
			<span class="text-xs text-secondary">
				{search ? 'No matching packages' : 'Edit package.json to add packages.'}
			</span>
		{/if}
	</div>
</PanelSection>
