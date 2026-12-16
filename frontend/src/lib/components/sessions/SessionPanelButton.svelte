<script lang="ts" module>
	import type { ChatJobsAttention } from '$lib/components/copilot/chat/shared'

	/** A status the session panel's button shows while the panel is closed: drafts waiting
	 * to be deployed, or what the session's jobs most need said about them. */
	export type SessionPanelStatus = 'drafts' | ChatJobsAttention
</script>

<script lang="ts">
	import { Check, Diff, Hourglass, Layers, X } from 'lucide-svelte'
	import { Button } from '$lib/components/common'
	import Badge from '$lib/components/common/badge/Badge.svelte'
	import type { BadgeColor } from '$lib/components/common/badge/model'
	import RunningStatusIcon from '$lib/components/runs/RunningStatusIcon.svelte'

	// The panel's button is an icon with no text. Closed, it carries one chip per status, each
	// drawn as the panel's rows draw it: the colour of an edit's Draft badge, a job's status icon.
	let {
		open,
		statuses,
		summary,
		onToggle
	}: {
		open: boolean
		statuses: SessionPanelStatus[]
		/** What the session holds, in words, for the tooltip: the button itself has no count. */
		summary: string
		onToggle: () => void
	} = $props()

	const CHIPS: Record<SessionPanelStatus, { color: BadgeColor; icon: any }> = {
		drafts: { color: 'indigo', icon: Diff },
		suspended: { color: 'violet', icon: Hourglass },
		running: { color: 'yellow', icon: RunningStatusIcon },
		queued: { color: 'orange', icon: Hourglass },
		failure: { color: 'red', icon: X },
		success: { color: 'green', icon: Check }
	}

	const title = $derived(
		open ? 'Hide session panel' : `Show session panel${summary ? `: ${summary}` : ''}`
	)
</script>

<Button
	variant="subtle"
	unifiedSize="sm"
	selected={open}
	{title}
	aria-label={title}
	aria-expanded={open}
	startIcon={{ icon: Layers }}
	iconOnly={open || statuses.length === 0}
	onClick={onToggle}
>
	<span class="flex items-center gap-1">
		{#each statuses as status (status)}
			{@const chip = CHIPS[status]}
			<Badge color={chip.color} baseClass="!px-1.5">
				<chip.icon size={14} />
			</Badge>
		{/each}
	</span>
</Button>
