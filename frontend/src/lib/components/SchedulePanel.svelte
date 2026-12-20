<script lang="ts">
	import ScheduleEditorInner from '$lib/components/triggers/schedules/ScheduleEditorInner.svelte'
	import Description from '$lib/components/Description.svelte'
	import { onMount } from 'svelte'
	let scheduleEditor = $state<ScheduleEditorInner | null>(null)
	let {
		selectedTrigger,
		isFlow,
		path,
		defaultValues = undefined,
		schema,
		customLabel = undefined,
		...restProps
	} = $props()
	const flowEditor = $derived(isFlow && restProps.isEditor)

	function openScheduleEditor(isFlow: boolean, isDraft: boolean) {
		if (isDraft) {
			scheduleEditor?.openNew(isFlow, path, defaultValues)
		} else {
			scheduleEditor?.openEdit(selectedTrigger.path, isFlow)
		}
	}

	onMount(() => {
		selectedTrigger?.type === 'schedule' &&
			scheduleEditor &&
			openScheduleEditor(isFlow, selectedTrigger.isDraft ?? false)
	})
</script>

<ScheduleEditorInner
	useDrawer={false}
	bind:this={scheduleEditor}
	hideTarget
	allowDraft
	trigger={selectedTrigger}
	draftSchema={schema}
	{flowEditor}
	{customLabel}
	{...restProps}
>
	{#snippet docDescription()}
		<div class="flex flex-col gap-2 pb-4">
			<Description link="https://www.windmill.dev/docs/core_concepts/scheduling">
				{#if flowEditor && selectedTrigger.isDraft}
					{#if restProps.isDeployed}
						This schedule stays in draft until you deploy it.
					{:else}
						This schedule stays in draft until you deploy the flow.
					{/if}
				{:else if restProps.isEditor && !selectedTrigger.isDraft && selectedTrigger.draftConfig}
					Choose Update here or deploy this schedule from Workspace Drafts. Deploying the {isFlow
						? 'flow'
						: 'script'} leaves these edits in draft.
				{:else if flowEditor}
					Changes to timing and inputs take effect when you update the schedule.
				{:else}
					Run scripts and flows automatically on a recurring basis using cron expressions.
				{/if}
			</Description>
		</div>
	{/snippet}
</ScheduleEditorInner>
<!-- hideTarget
	hidePath
    {header} -->
