<script lang="ts">
	import { innerWidth } from 'svelte/reactivity/window'
	import {
		Check,
		CircleAlert,
		CircleDot,
		Columns2,
		GitBranch,
		Hourglass,
		Repeat,
		Rows2
	} from 'lucide-svelte'
	import type { FlowSketch, SketchStep } from './flowSketch'

	let { sketch, small = false }: { sketch: FlowSketch; small?: boolean } = $props()
	const icons = {
		choice: GitBranch,
		parallel: Columns2,
		sequence: Rows2,
		pause: Hourglass,
		loop: Repeat
	}
	const marks = {
		completed: { icon: Check, color: 'text-green-600 dark:text-green-400' },
		failed: { icon: CircleAlert, color: 'text-red-600 dark:text-red-400' },
		active: { icon: CircleDot, color: 'text-orange-600 dark:text-orange-400' },
		waiting: { icon: Hourglass, color: 'text-orange-600 dark:text-orange-400' }
	}
</script>

{#snippet connector()}
	<span
		aria-hidden="true"
		class="mx-auto w-px bg-current opacity-50 {small ? 'h-px' : 'h-2 max-sm:h-1'}"
	></span>
{/snippet}

{#snippet step(node: SketchStep, untaken = false)}
	{@const Kind = node.kind === 'step' || node.kind === 'more' ? undefined : icons[node.kind]}
	{@const state =
		node.mark && node.mark !== 'skipped' && node.mark !== 'unstarted'
			? marks[node.mark]
			: undefined}
	{@const inactive = untaken || node.mark === 'skipped' || node.mark === 'unstarted'}
	{#if node.kind === 'more'}
		<span class="self-center text-2xs text-secondary" class:leading-2={small}
			>{small ? '···' : node.title}</span
		>
	{:else if small}
		{#if node.kind === 'choice'}
			<span class="mx-auto size-1.5 rotate-45 rounded-sm border !border-current"></span>
		{:else if node.kind === 'loop' || node.kind === 'pause'}
			{@const Symbol = node.kind === 'loop' ? Repeat : Hourglass}
			<Symbol class="mx-auto shrink-0" size={8} />
		{:else}
			<span
				class="mx-auto flex h-1.5 w-3 max-w-full items-center justify-center rounded-sm border !border-current {inactive
					? 'border-dashed'
					: ''}"
			>
				{#if node.kind === 'parallel'}
					<span class="h-full w-px bg-current"></span>
				{/if}
			</span>
		{/if}
	{:else}
		<span
			class="mx-auto flex w-fit max-w-full items-center justify-center gap-1 rounded-md border px-2 py-1 text-xs {inactive
				? 'border-dashed text-secondary'
				: 'bg-surface-tertiary text-primary'}"
		>
			{#if state}
				<state.icon class="shrink-0 {state.color}" size={14} />
			{:else if Kind}
				<Kind class="shrink-0 text-secondary" size={14} />
			{/if}
			{#if state}<span class="sr-only">{node.mark}</span>{/if}
			<span class="line-clamp-3 min-w-0 break-words text-center"
				>{node.title}{#if inactive && !untaken}<span class="text-2xs"
						>{node.mark === 'skipped' ? ' · Skipped' : ' · Not run'}</span
					>{:else if node.detail}<span class="text-2xs text-secondary">{' · '}{node.detail}</span
					>{/if}</span
			>
		</span>
	{/if}
{/snippet}

{#snippet split(three: boolean, bottom = false)}
	<span
		aria-hidden="true"
		class="relative mx-auto !border-current border-x opacity-50 {small ? 'h-0.5' : 'h-2'} {three
			? 'w-2/3'
			: 'w-1/2'} {bottom ? 'rounded-b-md border-b' : 'rounded-t-md border-t'}"
	>
		{#if three}<span class="mx-auto block h-full w-px bg-current"></span>{/if}
	</span>
{/snippet}

<span
	aria-hidden={small}
	class="flex flex-col items-stretch justify-center text-secondary {small ? 'w-14' : 'w-full'}"
>
	{#each sketch.steps as node, i (node)}
		{#if i}{@render connector()}{/if}
		{@render step(node)}
		{#if node.branches}
			{@const three = node.branches.length === 3}
			{@const stacked = !small && three && (innerWidth.current ?? 0) < 420}
			{@render connector()}
			{#if !stacked}{@render split(three)}{/if}
			<span
				class="grid {stacked
					? 'gap-1 rounded-md border border-light p-1'
					: three
						? 'grid-cols-3'
						: 'grid-cols-2'}"
			>
				{#each node.branches as arm (arm)}
					<span
						class="min-w-0 {stacked
							? 'grid grid-cols-3 items-center gap-1'
							: small
								? 'flex flex-col px-0.5'
								: 'flex flex-col px-1'} {arm.taken === false ? 'text-hint' : ''}"
					>
						{#if !small}
							<span
								class="flex items-center gap-1 text-2xs {stacked
									? ''
									: 'justify-center pb-1'} {arm.taken
									? 'font-medium text-primary'
									: 'text-secondary'}"
							>
								{#if arm.taken}
									<Check size={12} class="shrink-0 text-green-600 dark:text-green-400" />
									<span class="sr-only">Taken</span>
								{:else if arm.taken === false}
									<span class="sr-only">Not taken</span>
								{/if}
								<span class={stacked ? 'line-clamp-3 break-words' : 'truncate'}>{arm.name}</span>
							</span>
						{/if}
						<span class={stacked ? 'col-span-2 flex min-w-0 flex-col' : 'contents'}>
							{#each arm.steps as child, j (child)}
								{#if j}{@render connector()}{/if}
								{@render step(child, arm.taken === false)}
							{/each}
							{#if !stacked}<span aria-hidden="true" class="mx-auto w-px grow bg-current opacity-50"
								></span>{/if}
						</span>
					</span>
				{/each}
			</span>
			{#if !stacked}{@render split(three, true)}{/if}
			{#if node.onSuccess && !small}
				{@render connector()}
				<span class="self-center text-2xs text-secondary">On success</span>
			{/if}
		{/if}
	{/each}
</span>
