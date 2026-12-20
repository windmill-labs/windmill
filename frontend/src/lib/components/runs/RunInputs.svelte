<script lang="ts">
	import type { Snippet } from 'svelte'
	import { FlowService, ScriptService, type Job } from '$lib/gen'
	import JobArgs from '../JobArgs.svelte'
	import { Section, Skeleton } from '../common'
	import type { InputSchema } from './inputFields'
	import type { ResultScope } from './resultLabel'

	let {
		args,
		id,
		workspace,
		schema,
		fallbackOrder,
		cardClass = 'p-3',
		scope,
		label,
		headerAction,
		source,
		compact = false
	}: {
		args: unknown
		id?: string
		workspace?: string
		schema?: InputSchema
		fallbackOrder?: string[]
		cardClass?: string
		scope?: ResultScope
		label?: string
		headerAction?: Snippet
		/** Set only for a job whose exact deployed definition can be requested. */
		source?: Partial<Pick<Job, 'job_kind' | 'script_hash'>>
		/** Inside a panel that already names the run: a caption and the values, with no card. */
		compact?: boolean
	} = $props()

	const title = $derived(label ?? (scope ? `${scope} inputs received` : 'Inputs received'))
	const none = $derived(
		args != null &&
			typeof args === 'object' &&
			!Array.isArray(args) &&
			Object.keys(args).length === 0
	)

	const kind = $derived(source?.job_kind)
	const hash = $derived(source?.script_hash)
	const fallback = $derived(fallbackOrder ? { order: fallbackOrder } : undefined)
	// Preview jobs often have no schema. Looking up the current path could give
	// an older run a different field meaning, unit or default.
	const definition = $derived.by(() => {
		if (schema || !hash || !workspace) return
		if (kind === 'script') return ScriptService.getScriptByHash({ workspace, hash })
		if (kind === 'flow' && /^[a-f0-9]+$/i.test(hash)) {
			const version = Number.parseInt(hash, 16)
			if (Number.isSafeInteger(version)) return FlowService.getFlowVersion({ workspace, version })
		}
	})
</script>

{#snippet card(toggle: Snippet | undefined, content: Snippet)}
	<Section
		label={title}
		small
		compact
		wrapperClass="[container-type:inline-size]"
		headerClass="flex-col items-start gap-0 [@container(min-width:400px)]:flex-row [@container(min-width:400px)]:items-center [@container(min-width:400px)]:gap-2 {compact
			? 'font-normal text-secondary'
			: ''}"
		class={compact ? '' : `rounded-md border bg-surface-tertiary ${cardClass}`}
	>
		{#snippet labelExtra()}
			{#if id && toggle && !scope}
				<span class="text-2xs font-normal text-secondary">Read-only</span>
			{/if}
		{/snippet}
		{#snippet action()}
			{#if headerAction}
				<div
					class="flex w-full flex-wrap items-center gap-1 [@container(min-width:352px)]:contents"
				>
					{@render toggle?.()}
					<div class="ml-auto">{@render headerAction()}</div>
				</div>
			{:else}
				{@render toggle?.()}
			{/if}
		{/snippet}
		{@render content()}
	</Section>
{/snippet}

{#snippet loading()}
	<Skeleton layout={[[2], 0.5, [2]]} />
{/snippet}

{#snippet inputs(inputSchema?: InputSchema)}
	<JobArgs {args} {id} {workspace} inspect schema={inputSchema} layout={card} />
{/snippet}

{#if compact && none}
	<p class="text-xs text-secondary">No {title.charAt(0).toLowerCase()}{title.slice(1)}</p>
{:else if definition}
	{#await definition}
		{@render card(undefined, loading)}
	{:then run}
		{@render inputs(run.schema ?? fallback)}
	{:catch}
		{@render inputs(fallback)}
	{/await}
{:else}
	{@render inputs(schema ?? fallback)}
{/if}
