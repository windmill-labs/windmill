<script lang="ts">
	import { ShieldCheck } from 'lucide-svelte'
	import { untrack } from 'svelte'
	import { Alert, Button } from '$lib/components/common'
	import SchemaForm from '$lib/components/SchemaForm.svelte'
	import DisplayResult from '$lib/components/DisplayResult.svelte'
	import DenyReason from '$lib/components/approvals/DenyReason.svelte'
	import { enterpriseLicense } from '$lib/stores'
	import { emptyString } from '$lib/utils'
	import type { ApprovalAnswer, ApprovalRequestDisplay } from './shared'

	interface Props {
		request: ApprovalRequestDisplay
		/** Absent where no loop is waiting on the card: it then renders inert. */
		answer?: (answer: ApprovalAnswer | undefined) => void
	}

	let { request, answer }: Props = $props()

	// Snapshots taken once, not the request's own values: those are `$state` proxies off the
	// transcript, SchemaForm edits args and schema in place, and the user's edits must outlive
	// any rewrite of the message.
	let args = $state(untrack(() => $state.snapshot(request.args)) as Record<string, any>)
	const schema = untrack(() => $state.snapshot(request.schema)) as Record<string, any> | undefined
	const hasForm = Object.keys(schema?.properties ?? {}).length > 0
	let valid = $state(true)
	let answered = $state(false)

	function send(a: ApprovalAnswer | undefined) {
		if (answered || !answer) return
		answered = true
		answer(a)
	}
</script>

<div
	class="my-1 overflow-hidden rounded-md border border-border-selected bg-surface-tertiary shadow-md"
>
	<div class="flex items-center gap-2 border-b border-border-light bg-surface-secondary px-3 py-2">
		<ShieldCheck class="h-3.5 w-3.5 shrink-0 text-emphasis" />
		<span class="text-xs font-semibold text-emphasis">Approval</span>
		<span class="min-w-0 truncate font-mono text-2xs text-secondary">
			{request.flowPath ?? 'flow'} · {request.jobId}
		</span>
	</div>
	<div class="flex flex-col gap-3 p-3">
		<p class="text-xs text-secondary">
			The AI proposes to <span class="font-semibold text-emphasis">{request.proposed}</span> this
			run.{#if request.proposed === 'deny' && request.reason}
				Reason: {request.reason}{/if}
		</p>
		{#if request.description != undefined}
			<DisplayResult noControls result={request.description} />
		{/if}
		{#if hasForm && schema}
			{#if emptyString($enterpriseLicense)}
				<Alert type="warning" title="Adding a form to the approval page is an EE feature" />
			{:else}
				<SchemaForm onlyMaskPassword noVariablePicker bind:isValid={valid} {schema} bind:args />
			{/if}
		{/if}
		<div class="flex items-center justify-between gap-2">
			<Button
				variant="subtle"
				unifiedSize="sm"
				disabled={answered || !answer}
				onClick={() => send(undefined)}
			>
				Dismiss
			</Button>
			<div class="flex items-center gap-2">
				<DenyReason
					confirmLabel="Deny"
					disabled={answered || !answer}
					onDeny={(reason) => send({ approved: false, payload: {}, reason })}
				>
					{#snippet button()}
						<Button
							variant="default"
							destructive
							unifiedSize="sm"
							disabled={answered || !answer}
							nonCaptureEvent
						>
							Deny
						</Button>
					{/snippet}
				</DenyReason>
				<Button
					variant="accent"
					unifiedSize="sm"
					disabled={answered || !answer || !valid}
					onClick={() => send({ approved: true, payload: $state.snapshot(args) })}
				>
					Approve
				</Button>
			</div>
		</div>
	</div>
</div>
