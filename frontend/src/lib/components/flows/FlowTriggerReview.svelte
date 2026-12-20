<script lang="ts">
	import { onDestroy } from 'svelte'
	import DraftChangesConfirmationModal from '$lib/components/common/confirmationModal/DraftChangesConfirmationModal.svelte'
	import { setOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import type { Trigger } from '$lib/components/triggers/utils'
	import type { FlowTriggerReviewRequest } from '$lib/utils_draft_deploy'

	let pending = $state.raw<
		(FlowTriggerReviewRequest & { resolve: (selection?: Trigger[]) => void }) | undefined
	>()

	setOperatingWorkspace(() => pending?.workspace)

	export function ask(request: FlowTriggerReviewRequest): Promise<Trigger[] | undefined> {
		finish()
		return new Promise((resolve) => (pending = { ...request, resolve }))
	}

	function finish(selection?: Trigger[]) {
		pending?.resolve(selection)
		pending = undefined
	}

	onDestroy(() => finish())
</script>

{#if pending}
	<DraftChangesConfirmationModal
		open
		isFlow={pending.kind === 'flow'}
		destination={pending.destination}
		draftTriggers={pending.triggers}
		flowSchema={pending.runnable.schema}
		flowRunAs={pending.runnable.on_behalf_of}
		flowRunAsEmail={pending.runnable.on_behalf_of_email}
		on:canceled={() => finish()}
		on:confirmed={(event) => finish(event.detail.selectedTriggers)}
	/>
{/if}
