<script lang="ts">
	import { onMount } from 'svelte'
	import JobLoader from '$lib/components/JobLoader.svelte'

	interface Props {
		/** Read once: mount one watcher per job. */
		jobId: string
		workspace: string | undefined
		onEnd: (jobId: string) => void
	}

	let { jobId, workspace, onEnd }: Props = $props()

	let loader: JobLoader | undefined = $state(undefined)

	onMount(() => {
		const id = jobId
		// A job that cannot be loaded ends the watch too: nothing else would ever report its end.
		loader?.watchJob(id, { done: () => onEnd(id), doneError: () => onEnd(id) })
	})
</script>

<JobLoader noLogs noCode workspaceOverride={workspace} bind:this={loader} />
