<script lang="ts">
	import { Button, CopyButton } from '$lib/components/common'
	import { ChevronDownIcon, ChevronRightIcon, RefreshCwIcon } from 'lucide-svelte'
	import { useActingUser } from '$lib/actingUser.svelte'
	import { withWorkspaceParam } from '$lib/components/sessions/sessionMode.svelte'
	import type { ProviderErrorSummary } from '../providerError'

	interface Props {
		errorDetail?: ProviderErrorSummary
		/** The chat's workspace: the failed request used its AI settings. */
		workspace: string | undefined
		onRetry: () => void
	}

	let { errorDetail, workspace, onRetry }: Props = $props()

	// The chat view sets no operating-workspace context, so `useOperatingUser` would answer for
	// the browsed workspace, not the one whose settings the link opens.
	const user = useActingUser(() => workspace)
	const canEditAiSettings = $derived(
		Boolean(user.current?.is_admin || user.current?.is_super_admin)
	)

	let showDetails = $state(false)
	const hasDetails = $derived(
		!!errorDetail && (errorDetail.details.length > 0 || !!errorDetail.raw)
	)
	const detailsText = $derived(
		errorDetail
			? [
					errorDetail.text,
					...errorDetail.details.map((d) => `${d.label}: ${d.value}`),
					...(errorDetail.raw ? ['', errorDetail.raw] : [])
				].join('\n')
			: ''
	)
</script>

<div class="px-2 -mt-1">
	<div class="flex items-start justify-between gap-2">
		<div class="min-w-0 text-xs text-red-600 dark:text-red-400 break-words">
			{#if errorDetail}
				<p>The AI request failed: {errorDetail.text}</p>
				{#if errorDetail.hint}
					<p class="mt-1">{errorDetail.hint}</p>
				{/if}
				{#if errorDetail.auth}
					<p class="mt-1">
						{#if canEditAiSettings}
							Check the provider key in the
							<a
								href={withWorkspaceParam('/workspace_settings?tab=ai', workspace)}
								class="underline">Windmill AI settings</a
							>.
						{:else if user.resolved(workspace)}
							Ask a workspace admin to check the provider key in the Windmill AI settings.
						{/if}
					</p>
				{/if}
			{/if}
		</div>
		<div class="flex items-center gap-1 shrink-0">
			{#if hasDetails}
				<Button
					unifiedSize="xs"
					variant="subtle"
					aria-expanded={showDetails}
					startIcon={{ icon: showDetails ? ChevronDownIcon : ChevronRightIcon }}
					onclick={() => (showDetails = !showDetails)}
				>
					Details
				</Button>
			{/if}
			<Button
				unifiedSize="xs"
				variant="default"
				title="Retry generation"
				startIcon={{ icon: RefreshCwIcon }}
				onclick={onRetry}
			>
				Retry
			</Button>
		</div>
	</div>
	{#if showDetails && errorDetail}
		<div
			class="mt-2 rounded-md border border-border-light bg-surface-secondary p-2 text-2xs text-secondary"
		>
			<div class="flex items-start justify-between gap-2">
				<dl class="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-0.5">
					{#each errorDetail.details as detail (detail.label)}
						<dt class="text-tertiary">{detail.label}</dt>
						<dd class="font-mono break-all">{detail.value}</dd>
					{/each}
				</dl>
				<CopyButton value={detailsText} title="Copy the error details" />
			</div>
			{#if errorDetail.raw}
				<pre class="mt-2 max-h-48 overflow-auto whitespace-pre-wrap break-all font-mono"
					>{errorDetail.raw}</pre
				>
			{/if}
		</div>
	{/if}
</div>
