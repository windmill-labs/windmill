<!--
@component
Loads the run the session has on screen, drawing nothing: the released run viewer, unseen,
fills `session.job` and `session.moduleStates`, and writes each step's result into the editor's
`flowStateStore` as it does in the run page's own preview.
-->
<script lang="ts">
	import { getContext, untrack } from 'svelte'
	import FlowStatusViewer from '$lib/components/FlowStatusViewer.svelte'
	import ModuleTest from '$lib/components/ModuleTest.svelte'
	import type { FlowEditorContext } from '../types'
	import FlowRunEndWatcher from './FlowRunEndWatcher.svelte'
	import type { FlowTestSession } from './flowTestSession.svelte'

	interface Props {
		session: FlowTestSession
	}

	let { session }: Props = $props()

	const { flowStateStore, flowStore } = getContext<FlowEditorContext>('FlowEditorContext')

	// Their graph nodes hold no test instance, and a test ends with the instance running it: one
	// held by their panel would end when another step is opened.
	const stepsWithoutNodeTest = $derived(
		[flowStore.val.value?.failure_module, flowStore.val.value?.preprocessor_module].filter(
			(mod) => mod !== undefined
		)
	)

	let viewer: FlowStatusViewer | undefined = $state(undefined)
	untrack(() => session).setIterationSelector((choice) => viewer?.selectIteration(choice))
</script>

{#if session.runId}
	<!-- Hidden, not only `render={false}`: the viewer still lays out its wrappers and alerts. -->
	<div class="hidden">
		<!-- One viewer per run. A viewer kept across runs hands its nested viewers the `flowState`
		     object it was mounted with, which the editor may have replaced since, and on a new job
		     id it deletes whole `flowState` entries, a step's schema included. -->
		{#key session.runId}
			<FlowStatusViewer
				bind:this={viewer}
				jobId={session.runId}
				workspaceId={session.workspace}
				render={false}
				streamStepLogs={!session.runLogsCollapsed && session.job?.type === 'QueuedJob'}
				bind:job={session.job}
				bind:localModuleStates={session.moduleStates}
				bind:localDurationStatuses={session.durationStatuses}
				bind:flowState={flowStateStore.val}
				bind:isOwner={session.isOwner}
				suspendStatus={session.suspendStatus}
				keepStepState={(stepId) => session.isTestedAlone(stepId)}
				watchLoop={session.watchLoop}
				onJobsLoaded={({ job }) => session.runLoaded(job)}
				onDone={({ job }) => session.runDone(job)}
			/>
		{/key}
	</div>
{/if}

{#if session.startedRunOffScreen}
	{#key session.startedRunOffScreen}
		<FlowRunEndWatcher
			jobId={session.startedRunOffScreen}
			workspace={session.workspace}
			onEnd={(id) => session.startedRunDone(id)}
		/>
	{/key}
{/if}

{#each stepsWithoutNodeTest as mod (mod.id)}
	<ModuleTest {mod} />
{/each}
