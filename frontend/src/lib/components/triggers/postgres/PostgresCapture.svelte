<script lang="ts">
	import { fade } from 'svelte/transition'
	import type { CaptureInfo } from '../CaptureSection.svelte'
	import CaptureSection from '../CaptureSection.svelte'

	interface Props {
		captureInfo?: CaptureInfo | undefined
		isValid: boolean
		captureLoading?: boolean
		triggerDeployed?: boolean
	}

	let {
		captureInfo = undefined,
		isValid = false,
		captureLoading = false,
		triggerDeployed = false
	}: Props = $props()
</script>

{#if captureInfo}
	<CaptureSection
		captureType="postgres"
		disabled={!isValid}
		{captureInfo}
		on:captureToggle
		on:applyArgs
		on:updateSchema
		on:addPreprocessor
		{captureLoading}
		displayAlert={triggerDeployed}
	>
		{#snippet description()}
			{#if captureInfo.active}
				{#if captureInfo.connectionInfo?.connected}
					<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
						Listening to Postgres database transactions...
					</p>
				{:else}
					<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
						Connecting to Postgres database...
					</p>
				{/if}
			{:else}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Start listening to receive Postgres database transactions.
				</p>
			{/if}
		{/snippet}
	</CaptureSection>
{/if}
