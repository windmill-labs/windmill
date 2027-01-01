<!--
@component
"In this fork" on the run page of a job in a Git model fork: each connection the run asked for and
what it got under live's "In forks" setting.
-->
<script lang="ts">
	import { resource } from 'runed'
	import { Ban, FlaskConical, Share2 } from 'lucide-svelte'
	import { GitModelService, type GitModelConnectionAccess } from '$lib/gen'
	import { gitModelState } from './gitModel.svelte'

	interface Props {
		workspace: string
		jobId: string
		/** Changes when the run moves on, to read what it asked for again. */
		jobState: string | undefined
		/** The flow's definition, for its steps' names. */
		flowValue?: unknown
	}

	let { workspace, jobId, jobState, flowValue }: Props = $props()

	const isFork = $derived(!!gitModelState(workspace)?.fork)

	const reads = resource(
		[() => workspace, () => jobId, () => jobState, () => isFork],
		async ([ws, id, _state, fork]) =>
			fork && id ? GitModelService.listGitModelJobConnections({ workspace: ws, jobId: id }) : []
	)

	/** Step id → summary, over the whole flow (branches and loops included). */
	const stepNames = $derived.by(() => {
		const names: Record<string, string> = {}
		const walk = (v: unknown) => {
			if (Array.isArray(v)) v.forEach(walk)
			else if (v && typeof v === 'object') {
				const o = v as Record<string, unknown>
				if (typeof o.id === 'string' && typeof o.summary === 'string' && o.summary) {
					names[o.id] = o.summary
				}
				Object.values(o).forEach(walk)
			}
		}
		walk(flowValue)
		return names
	})

	const outcomeText: Record<GitModelConnectionAccess['outcome'], string> = {
		test: 'test value',
		live: 'live value',
		none: 'not available, nothing was sent'
	}
	const outcomeIcon = { test: FlaskConical, live: Share2, none: Ban }
</script>

{#if isFork && reads.current && reads.current.length > 0}
	<div
		class="mt-4 rounded-md border bg-surface-tertiary p-3 flex flex-col gap-2"
		data-testid="fork-run-reach"
	>
		<div class="text-xs font-semibold text-emphasis">In this fork</div>
		<ul class="flex flex-col gap-1.5 text-xs text-secondary">
			{#each reads.current as r (`${r.step ?? ''}:${r.kind}:${r.path}:${r.outcome}`)}
				{@const Icon = outcomeIcon[r.outcome]}
				<li
					class="flex items-center gap-2"
					data-testid="fork-run-reach-row"
					data-outcome={r.outcome}
				>
					<Icon size={14} class="shrink-0" />
					{#if r.step}
						<span class="text-primary">
							<span class="font-mono text-2xs text-tertiary">{r.step}</span>
							{stepNames[r.step] ?? ''}:
						</span>
					{/if}
					<span class="font-mono text-2xs text-primary">{r.path}</span>
					<span>→ {outcomeText[r.outcome]}</span>
				</li>
			{/each}
		</ul>
	</div>
{/if}
