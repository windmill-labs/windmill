<script lang="ts">
	import Badge from '../common/badge/Badge.svelte'
	import { getTriggerLabel, standaloneTriggerDraftKind, type Trigger } from './utils'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { getLocalDraftHint } from '$lib/localDraftHints.svelte'
	import { twMerge } from 'tailwind-merge'

	let {
		trigger,
		discard,
		label: labelOverride
	}: {
		trigger: Trigger
		discard?: boolean
		/** Shown instead of the trigger's own label; empty shows the badges alone. */
		label?: string
	} = $props()

	let label = $derived.by(() => labelOverride ?? getTriggerLabel(trigger))
	const operatingWorkspace = useOperatingWorkspace()
	const hasDraft = $derived.by(() => {
		const kind = standaloneTriggerDraftKind(trigger)
		return kind && trigger.path
			? (getLocalDraftHint($operatingWorkspace, kind, trigger.path) ?? trigger.hasDraft)
			: false
	})
</script>

{#if label}
	<span class={twMerge('truncate pr-2', discard ? 'line-through' : '')} title={label}>
		{label}
	</span>
{/if}

<!-- Small, as the draft badge of every list in the app. -->
{#if trigger.type === 'default_email' || trigger.type === 'webhook' || trigger.type === 'cli'}
	<Badge small color="gray" title="Every deployed flow and script has it">Built in</Badge>
{/if}

{#if !trigger.isDraft && (trigger.draftConfig || hasDraft)}
	<Badge small color="orange" title="Has changes that are not deployed yet">Modified</Badge>
{/if}

{#if trigger.isDraft}
	<Badge small color="indigo" title="Not deployed yet">Draft</Badge>
{/if}
