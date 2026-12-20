<script lang="ts">
	import { encodePathParam } from '$lib/apiPathParams'
	import type { CaptureInfo } from '../CaptureSection.svelte'
	import CaptureSection from '../CaptureSection.svelte'
	import { Url } from '$lib/components/common'
	import { fade } from 'svelte/transition'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		captureInfo?: CaptureInfo | undefined
		isValid?: boolean | undefined
		deliveryType?: 'push' | 'pull'
		captureLoading?: boolean
		triggerDeployed?: boolean
	}

	let {
		captureInfo = undefined,
		isValid = undefined,
		deliveryType = 'pull',
		captureLoading = false,
		triggerDeployed = false
	}: Props = $props()

	function getCaptureUrl(captureInfo: CaptureInfo | undefined) {
		if (!captureInfo) {
			return
		}
		return `${window.location.origin}/api/w/${encodePathParam('workspace', $operatingWorkspace ?? '')}/capture_u/gcp/${
			captureInfo.isFlow ? 'flow' : 'script'
		}/${captureInfo.path}`
	}
</script>

{#if captureInfo}
	<CaptureSection
		captureType="gcp"
		disabled={isValid === false}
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
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Listening to GCP Pub/Sub events...
				</p>
			{:else}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Start listening to receive GCP Pub/Sub events.
				</p>
			{/if}
		{/snippet}

		{#if deliveryType === 'push'}
			{@const captureUrl = getCaptureUrl(captureInfo)}
			<Url url={captureUrl} label="Test URL" />
		{/if}
	</CaptureSection>
{/if}
