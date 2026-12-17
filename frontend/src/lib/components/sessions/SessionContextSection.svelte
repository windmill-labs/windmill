<script lang="ts">
	import type { AssistantSettingsSection } from '$lib/components/copilot/chat/AssistantSettingsModal.svelte'
	import SessionPanelSection from './SessionPanelSection.svelte'
	import { Button } from '$lib/components/common'
	import type { SessionContextLine } from './sessionContextLines'

	// What the assistant works with in this session. The lines only say what is on: one opens
	// the assistant settings on the section that lists it in full.
	let {
		lines,
		onOpenSettings
	}: {
		lines: SessionContextLine[]
		/** Absent while the chat is not mounted: the lines then only inform. */
		onOpenSettings?: (section: AssistantSettingsSection) => void
	} = $props()

	const LINE_CLASS =
		'-mx-2 flex items-center gap-2 rounded-md px-2 py-1 text-left text-xs font-normal'

	// The line's label is not on screen, so its tooltip starts with it.
	const tooltip = (line: SessionContextLine) =>
		line.names.length > 0 ? `${line.label}: ${line.title}` : (line.empty ?? line.label)
</script>

{#snippet content(line: SessionContextLine)}
	<line.icon size={12} class="shrink-0 text-tertiary" aria-hidden="true" />
	<span class="sr-only">{line.label}:</span>
	<span class="flex min-w-0 flex-1 gap-1 text-primary">
		{#if line.names.length === 0}
			<span class="truncate text-tertiary">{line.empty}</span>
		{:else}
			<span class="truncate">
				{#each line.names as name, i (i)}{i > 0 ? ', ' : ''}<span
						class={name.path ? 'font-mono' : ''}>{name.text}</span
					>{/each}
			</span>
			{#if line.more > 0}
				<span class="shrink-0 text-tertiary">+{line.more}</span>
			{/if}
		{/if}
	</span>
{/snippet}

<SessionPanelSection heading="Context" count={lines.length}>
	<div class="flex flex-col">
		{#each lines as line (line.label)}
			{@const section = line.section}
			{#if section && onOpenSettings}
				<Button
					variant="subtle"
					unifiedSize="xs"
					title={tooltip(line)}
					aria-label="{tooltip(line)}. See in the assistant settings"
					onClick={() => onOpenSettings(section)}
					wrapperClasses="-mx-2"
					btnClasses="{LINE_CLASS} mx-0 h-auto justify-start text-primary hover:bg-surface-hover focus-visible:ring-0 focus-visible:bg-surface-hover"
				>
					{@render content(line)}
				</Button>
			{:else}
				<div class={LINE_CLASS} title={tooltip(line)}>{@render content(line)}</div>
			{/if}
		{/each}
	</div>
</SessionPanelSection>
