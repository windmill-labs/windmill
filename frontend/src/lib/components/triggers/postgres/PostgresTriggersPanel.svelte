<script lang="ts">
	import { isCloudHosted } from '$lib/cloud'
	import { Alert } from '$lib/components/common'
	import PostgresTriggerEditorInner from './PostgresTriggerEditorInner.svelte'
	import Description from '$lib/components/Description.svelte'
	import { onMount } from 'svelte'

	let {
		isFlow,
		path,
		selectedTrigger,
		isDeployed = false,
		isEditor = false,
		defaultValues = undefined,
		newDraft = false,
		customLabel = undefined,
		...props
	} = $props()

	let postgresTriggerEditor: PostgresTriggerEditorInner | undefined = $state(undefined)

	async function openPostgresTriggerEditor(isFlow: boolean, isDraft: boolean) {
		if (isDraft) {
			postgresTriggerEditor?.openNew(isFlow, path, defaultValues, newDraft)
		} else {
			postgresTriggerEditor?.openEdit(selectedTrigger.path, isFlow, defaultValues)
		}
	}

	onMount(() => {
		postgresTriggerEditor && openPostgresTriggerEditor(isFlow, selectedTrigger.isDraft ?? false)
	})

	const cloudDisabled = $derived(isCloudHosted())
</script>

<div class="flex flex-col gap-4">
	<PostgresTriggerEditorInner
		bind:this={postgresTriggerEditor}
		useDrawer={false}
		hideTarget
		hideTooltips={!isDeployed || cloudDisabled}
		allowDraft={true}
		trigger={selectedTrigger}
		{isEditor}
		{isDeployed}
		{cloudDisabled}
		{customLabel}
		{...props}
	>
		{#snippet description()}
			{#if cloudDisabled}
				<Alert title="Not compatible with multi-tenant cloud" type="warning" size="xs">
					Postgres triggers are disabled in the multi-tenant cloud.
				</Alert>
			{:else}
				<Description link="https://www.windmill.dev/docs/core_concepts/postgres_triggers">
					Run this {isFlow ? 'flow' : 'script'} when rows are inserted, updated or deleted in a Postgres
					database.
				</Description>
			{/if}
		{/snippet}
	</PostgresTriggerEditorInner>
</div>
