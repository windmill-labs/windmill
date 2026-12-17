<script lang="ts">
	import type { McpWorkspaceAccess } from '$lib/gen'
	import { Button } from '$lib/components/common'
	import { copyToClipboard } from '$lib/utils'
	import { ChevronDown, ChevronRight, Copy } from 'lucide-svelte'
	import { workspaceMcpUrl } from './workspaceAccess'

	interface Props {
		/** Workspaces whose role offers scripts and flows as tools, which a connection covering
		 *  several workspaces leaves out. */
		workspaces: McpWorkspaceAccess[]
		/** Each needs a connection of its own, none of the others being included either. */
		onTheirOwn?: boolean
		/** A read-only connection, which runs no tool, so their URLs would give it nothing. */
		readOnly?: boolean
		/** Offers each workspace's own URL to copy. */
		showUrl?: boolean
		/** Narrows the connection to that workspace; none hides the button. */
		onSelect?: (id: string) => void
	}

	let {
		workspaces,
		onTheirOwn = false,
		readOnly = false,
		showUrl = false,
		onSelect
	}: Props = $props()

	let open = $state(false)
	const one = $derived(workspaces.length === 1)
	const urlHint = $derived(`add ${one ? 'its' : 'each'} workspace URL to your AI client`)
	const explanation = $derived(
		'Scripts and flows as tools need a connection of their own' +
			(showUrl && onSelect
				? `: ${urlHint}, or select it here instead.`
				: showUrl
					? `: ${urlHint}.`
					: onSelect
						? ': select it here instead.'
						: '.')
	)
</script>

{#if workspaces.length > 0}
	<div class="flex flex-col gap-2 rounded-md border bg-surface-secondary p-3">
		<Button
			variant="subtle"
			unifiedSize="xs"
			btnClasses="-m-1 w-fit font-semibold text-emphasis"
			startIcon={{ icon: open ? ChevronDown : ChevronRight }}
			aria-expanded={open}
			onClick={() => (open = !open)}
		>
			{one ? 'Workspace' : 'Workspaces'}
			{workspaces.map((w) => w.name).join(', ')}
			{onTheirOwn
				? one
					? 'connects on its own'
					: 'connect on their own'
				: one
					? 'is not included'
					: 'are not included'}
		</Button>
		{#if open && readOnly}
			<p class="text-xs text-primary">
				{one ? 'Its role offers' : 'Their roles offer'} only scripts and flows as tools, which a read-only
				client cannot run.
			</p>
		{:else if open}
			<p class="text-xs text-primary">{explanation}</p>
			{#if showUrl || onSelect}
				<div class="flex flex-col gap-1">
					{#each workspaces as w (w.id)}
						<div class="flex items-center justify-between gap-2">
							{#if !one}
								<span class="text-xs font-semibold text-emphasis truncate">{w.name}</span>
							{/if}
							<div class="flex shrink-0 gap-1">
								{#if showUrl}
									<Button
										variant="default"
										unifiedSize="xs"
										startIcon={{ icon: Copy }}
										title={workspaceMcpUrl(w.id)}
										onClick={() => copyToClipboard(workspaceMcpUrl(w.id), true)}
									>
										Copy workspace URL
									</Button>
								{/if}
								{#if onSelect}
									<Button variant="default" unifiedSize="xs" onClick={() => onSelect(w.id)}>
										Select it
									</Button>
								{/if}
							</div>
						</div>
					{/each}
				</div>
			{/if}
		{/if}
	</div>
{/if}
