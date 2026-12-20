<!--
@component
Marks a test run: a script or flow run from its editor rather than from its deployed version. A
deployed run carries no mark.
-->
<script lang="ts" module>
	import type { Job } from '$lib/gen'
	import { TEST_JOB_KINDS } from './useJobsLoader.svelte'

	/** The same jobs as the runs page's test filter. */
	export function isTestRun(job: { job_kind?: Job['job_kind'] }): boolean {
		return !!job.job_kind && TEST_JOB_KINDS.includes(job.job_kind)
	}
</script>

<script lang="ts">
	import { FlaskConical } from 'lucide-svelte'
	import { Badge } from '$lib/components/common'

	let { job }: { job: { job_kind?: Job['job_kind'] } } = $props()
</script>

{#if isTestRun(job)}
	<Badge small color="indigo" title="A test run, started from the editor">
		<FlaskConical size={10} class="shrink-0" />
		Test
	</Badge>
{/if}
