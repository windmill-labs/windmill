<script lang="ts">
	import type { Job } from '$lib/gen'
	import { ExternalLink } from 'lucide-svelte'
	import { onMount, tick } from 'svelte'
	import JobLoader from '$lib/components/JobLoader.svelte'
	import JobStatusIcon from './JobStatusIcon.svelte'

	interface Props {
		/** The handler run as the parent's list returned it. */
		run: Job
		workspace: string
		/** Truncate the path: the compact header has a fixed width. */
		compact?: boolean
	}

	let { run, workspace, compact = false }: Props = $props()

	// A handler listed before it finished is followed through the job update stream, as the
	// run page follows its run, rather than by re-reading the parent's list.
	let unfinished = $derived(!('success' in run))
	let streamed: Job | undefined = $state(undefined)
	let loader: JobLoader | undefined = $state(undefined)
	// The list reread can see the handler finish before the stream does, which ends the stream
	// with its last value still running: a finished `run` wins.
	let shown = $derived(unfinished ? (streamed ?? run) : run)
	// The loader structuredClones its placeholder, which a reactive proxy cannot go through.
	let placeholder = $derived($state.snapshot(run) as Job)

	onMount(async () => {
		// The loader's bind:this is set after this component's onMount runs.
		await tick()
		if (unfinished) loader?.watchJob(run.id)
	})

	function status(job: Job): string {
		if (job.canceled) return 'Canceled'
		if (!('success' in job)) return job.running ? 'Running' : 'Waiting to start'
		return job.success ? 'Ran, succeeded' : 'Ran, failed'
	}
</script>

{#if unfinished}
	<JobLoader
		bind:this={loader}
		bind:job={streamed}
		noLogs
		workspaceOverride={workspace}
		loadPlaceholderJobOnStart={placeholder}
	/>
{/if}

<a
	href={`/run/${run.id}?workspace=${workspace}`}
	target="_blank"
	rel="noopener noreferrer"
	class="flex items-center gap-2 min-w-0 mt-1 text-xs text-primary w-fit max-w-full"
	title={`${status(shown)}. Open the error handler's run`}
>
	<JobStatusIcon job={shown} />
	<span class="text-secondary flex-shrink-0">
		{run.created_by === 'schedule_error_handler'
			? 'Schedule error handler triggered'
			: 'Error handler triggered'}
	</span>
	<!-- The header's title side is sized to its min-content, where a truncated path counts as
	     nothing, so the path truncates only where the panel's width is fixed. -->
	<span class={compact ? 'truncate' : 'whitespace-nowrap'}>{run.script_path ?? status(shown)}</span>
	<ExternalLink size={12} class="flex-shrink-0" />
</a>
