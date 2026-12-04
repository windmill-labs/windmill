<script lang="ts">
	import Button from '$lib/components/common/button/Button.svelte'
	import { type AuditLog } from '$lib/gen'
	import { displayDate } from '$lib/utils'
	import { ExternalLink, ListFilterPlus, X } from 'lucide-svelte'
	import Tooltip from '$lib/components/meltComponents/Tooltip.svelte'
	import { Highlight } from 'svelte-highlight'
	import { json } from 'svelte-highlight/languages'
	import HighlightTheme from '$lib/components/HighlightTheme.svelte'

	interface Props {
		logs: AuditLog[]
		selectedId?: number | undefined
		onClose?: () => void
		/** Filter the list down to the entries made with this token prefix, around `at`, the
		 *  entry's timestamp. */
		onFilterToken?: (prefix: string, at: string) => void
	}

	let { logs, selectedId = undefined, onClose, onFilterToken }: Props = $props()

	// `span` holds the caller's token prefix, except for job-minted worker tokens, which
	// stamp the job they run for instead.
	const JOB_SPAN_PREFIX = 'job-span-'

	const ViewFlowOp: AuditLog['operation'][] = ['jobs.run.flow', 'flows.create', 'flows.update']

	const ViewAppOp: AuditLog['operation'][] = ['apps.create', 'apps.update']
</script>

<HighlightTheme />

<div class="flex flex-col items-start">
	{#if selectedId}
		{@const log = logs.find((e) => e.id === selectedId)}
		{#if log}
			{@const runId = log.parameters?.uuid ?? log.parameters?.job_id}
			<div class="flex flex-row items-center justify-between gap-2 w-full px-4 py-2 border-b">
				<div class="flex flex-col min-w-0">
					<span class="text-xs font-semibold text-emphasis truncate">{log.operation}</span>
					<span class="text-2xs text-secondary">{displayDate(log.timestamp)}</span>
				</div>
				{#if onClose}
					<Button
						variant="subtle"
						unifiedSize="sm"
						iconOnly
						startIcon={{ icon: X }}
						onClick={onClose}
						aria-label="Close log details"
					/>
				{/if}
			</div>
			<div class="flex flex-col gap-6 w-full p-4">
				<div class="flex flex-col gap-1">
					<span class="font-semibold text-xs text-emphasis">ID</span>
					<span class="text-xs">{log.id}</span>
				</div>
				{#if log.span}
					{@const isJobSpan = log.span.startsWith(JOB_SPAN_PREFIX)}
					<div class="flex flex-col gap-1">
						<span class="font-semibold text-xs text-emphasis">
							{isJobSpan ? 'Job' : 'Token'}
						</span>
						{#if isJobSpan}
							<span class="text-xs break-all">{log.span.slice(JOB_SPAN_PREFIX.length)}</span>
						{:else}
							{@const tokenText = `${log.span}****${log.token_label ? ` (${log.token_label})` : ''}`}
							<div class="flex items-center gap-1">
								{#if log.token_owner}
									<Tooltip small>
										{#snippet text()}Owned by {log.token_owner}{/snippet}
										<span class="text-xs break-all">{tokenText}</span>
									</Tooltip>
								{:else}
									<span class="text-xs break-all">{tokenText}</span>
								{/if}
								{#if onFilterToken}
									<Button
										variant="subtle"
										unifiedSize="sm"
										iconOnly
										startIcon={{ icon: ListFilterPlus }}
										title="Show the entries made with this token around this one"
										onClick={() => onFilterToken(log.span!, log.timestamp)}
									/>
								{/if}
							</div>
						{/if}
					</div>
				{/if}
				{#if log.client_ip}
					<div class="flex flex-col gap-1">
						<span class="font-semibold text-xs text-emphasis">Client IP</span>
						<span class="text-xs break-all">{log.client_ip}</span>
					</div>
				{/if}
				{#if log.peer_ip}
					<div class="flex flex-col gap-1">
						<span class="font-semibold text-xs text-emphasis">Forwarded by</span>
						<span class="text-xs break-all">{log.peer_ip}</span>
					</div>
				{/if}
				{#if log.forwarded_for}
					<div class="flex flex-col gap-1">
						<span class="font-semibold text-xs text-emphasis">Forwarding header</span>
						<span class="text-xs break-all font-mono">{log.forwarded_for}</span>
					</div>
				{/if}
				{#if log.user_agent}
					<div class="flex flex-col gap-1">
						<span class="font-semibold text-xs text-emphasis">User agent</span>
						<span class="text-xs break-all">{log.user_agent}</span>
					</div>
				{/if}
				<div class="flex flex-col gap-1">
					<span class="font-semibold text-xs text-emphasis">Parameters</span>
					<div class="text-xs p-2 bg-surface-secondary rounded-md overflow-x-auto">
						<Highlight language={json} code={JSON.stringify(log.parameters, null, 2)} />
					</div>
				</div>

				{#if runId}
					<Button
						href={`run/${runId}?workspace=${log.workspace_id}`}
						variant="default"
						unifiedSize="md"
						target="_blank"
						endIcon={{ icon: ExternalLink }}
						wrapperClasses="w-fit"
					>
						View run
					</Button>
				{/if}

				{#if log.operation === 'jobs.run.script'}
					<Button
						href={`scripts/get/${log.resource}`}
						variant="default"
						unifiedSize="md"
						target="_blank"
						endIcon={{ icon: ExternalLink }}
						wrapperClasses="w-fit"
					>
						View script
					</Button>
				{/if}

				{#if ViewFlowOp.includes(log.operation)}
					<Button
						href={`flows/get/${log.resource}`}
						variant="default"
						unifiedSize="md"
						target="_blank"
						endIcon={{ icon: ExternalLink }}
						wrapperClasses="w-fit"
					>
						View flow
					</Button>
				{/if}
				{#if ViewAppOp.includes(log.operation)}
					<Button
						href={`apps/get/${log.resource}`}
						variant="default"
						unifiedSize="md"
						target="_blank"
						endIcon={{ icon: ExternalLink }}
						wrapperClasses="w-fit"
					>
						View app
					</Button>
				{/if}
			</div>
		{/if}
	{:else}
		<span class="p-4 text-xs text-primary font-normal">No log selected</span>
	{/if}
</div>
