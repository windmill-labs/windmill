<!--
@component
"What this run reached" on the run page of a job in a Git model fork: each connection the run asked for and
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

	/** `step` is the full path from the run (`loop/inner`); the innermost step names it. */
	function stepName(step: string): string {
		return stepNames[step.split('/').pop() ?? step] ?? ''
	}

	// Whether anything was sent depends on when the step asked; the step's error says which.
	const outcomeText: Record<GitModelConnectionAccess['outcome'], string> = {
		test: 'test value: used a test copy, not live',
		live: 'live value: used the real one, shared with forks by your admin',
		none: 'not available here, so the step stopped without sending'
	}
	const readsLive = $derived(!!reads.current?.some((r) => r.outcome === 'live'))
	const outcomeIcon = { test: FlaskConical, live: Share2, none: Ban }
</script>

{#if isFork && reads.current && reads.current.length > 0}
	<div
		class="mt-4 rounded-md border bg-surface-tertiary p-3 flex flex-col gap-2"
		data-testid="fork-run-reach"
	>
		<div class="flex flex-col gap-0.5">
			<div class="text-xs font-semibold text-emphasis">What this run reached</div>
			<div class="text-xs text-primary" data-testid="fork-run-reach-summary">
				{#if readsLive}
					This run is in your fork, not live. Connections marked live value are the real ones.
				{:else}
					This run is in your fork, not live: it used no live connection.
				{/if}
			</div>
		</div>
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
							{stepName(r.step)}:
						</span>
					{/if}
					<span class="font-mono text-2xs text-primary">{r.path}</span>
					<span>→ {outcomeText[r.outcome]}</span>
				</li>
			{/each}
		</ul>
	</div>
{/if}
