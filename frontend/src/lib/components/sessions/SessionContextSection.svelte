<script lang="ts">
	import type { AssistantSettingsSection } from '$lib/components/copilot/chat/AssistantSettingsModal.svelte'
	import SessionPanelGroup from './SessionPanelGroup.svelte'
	import { Button } from '$lib/components/common'
	import type { SessionContextLine } from './sessionContextLines'
	import WorkingInPicker from '$lib/components/copilot/chat/WorkingInPicker.svelte'
	import { getAiChatManager } from '$lib/components/copilot/chat/aiChatManagerContext'
	import { ChevronDown } from 'lucide-svelte'

	// What the assistant works with in this session, drawn as the assistant settings' own
	// navigation draws its sections (`SidebarNavigation`): icon, label, count. A line opens the
	// settings on its section; the working folders' line opens the composer's folder picker.
	let {
		lines,
		onOpenSettings
	}: {
		lines: SessionContextLine[]
		/** Absent while the chat is not mounted: the lines then only inform. */
		onOpenSettings?: (section: AssistantSettingsSection) => void
	} = $props()

	// The session's own chat: SessionWrapper puts it in context.
	const aiChatManager = getAiChatManager()

	const LINE_CLASS =
		'-mx-2 flex items-center gap-2 rounded-md px-2 py-1 text-left text-xs font-normal text-primary'

	const tooltip = (line: SessionContextLine) =>
		line.names.length > 0 ? `${line.label}: ${line.names.join(', ')}` : line.label
</script>

{#snippet content(line: SessionContextLine, menu = false)}
	<line.icon size={12} class="shrink-0 text-tertiary" aria-hidden="true" />
	<span class="min-w-0 truncate">{line.label}</span>
	<!-- The menu's chevron sits inside the pill, so every line's pill ends at the same edge. -->
	<span
		class="ml-auto flex shrink-0 items-center gap-0.5 rounded-full bg-surface-secondary px-1.5 py-0.5 text-2xs tabular-nums text-secondary"
	>
		{line.value}
		{#if menu}
			<ChevronDown size={10} class="-mr-0.5 shrink-0 text-tertiary" aria-hidden="true" />
		{/if}
	</span>
{/snippet}

<SessionPanelGroup heading="Context">
	<div class="flex flex-col">
		{#each lines as line (line.label)}
			{@const section = line.section}
			{#if line.workingIn && onOpenSettings}
				<!-- The picker draws this line inside its menu's trigger button. -->
				<WorkingInPicker
					ws={aiChatManager.operatingWorkspace ?? ''}
					placement="bottom-end"
					class="-mx-2 w-[calc(100%+1rem)] rounded-md hover:bg-surface-hover focus-visible:bg-surface-hover focus-visible:outline-none"
				>
					{#snippet trigger({ pickable })}
						<div class={pickable ? `${LINE_CLASS} mx-0 w-full` : LINE_CLASS} title={tooltip(line)}>
							{@render content(line, pickable)}
						</div>
					{/snippet}
				</WorkingInPicker>
			{:else if section && onOpenSettings}
				<Button
					variant="subtle"
					unifiedSize="xs"
					title={tooltip(line)}
					aria-label="{line.label}, {line.value}. See in the assistant settings"
					onClick={() => onOpenSettings(section)}
					wrapperClasses="-mx-2"
					btnClasses="{LINE_CLASS} mx-0 h-auto justify-start hover:bg-surface-hover focus-visible:ring-0 focus-visible:bg-surface-hover"
				>
					{@render content(line)}
				</Button>
			{:else}
				<div class={LINE_CLASS} title={tooltip(line)}>{@render content(line)}</div>
			{/if}
		{/each}
	</div>
</SessionPanelGroup>
