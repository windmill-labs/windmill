<script lang="ts">
	import Label from '$lib/components/Label.svelte'
	// import { page } from '$app/state'
	import type { CaptureInfo } from '../CaptureSection.svelte'
	import CaptureSection from '../CaptureSection.svelte'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		local_part: string | undefined
		emailDomain: string | null | undefined
		captureInfo?: CaptureInfo | undefined
		isValid?: boolean | undefined
		captureLoading?: boolean
	}

	let {
		local_part,
		emailDomain,
		captureInfo = undefined,
		isValid = undefined,
		captureLoading = false
	}: Props = $props()

	let captureEmail = $derived(`capture+${$operatingWorkspace}-${local_part}@${emailDomain}`)
</script>

{#if captureInfo}
	<CaptureSection
		captureType="email"
		disabled={isValid === false}
		{captureInfo}
		{captureLoading}
		on:captureToggle
		on:applyArgs
		on:updateSchema
		on:addPreprocessor
	>
		{#snippet description()}
			Send an email to this test address while listening.
		{/snippet}
		{#if emailDomain !== null}
			<Label label="Test email address" disabled={!captureInfo.active}>
				<ClipboardPanel content={captureEmail} disabled={!captureInfo.active} />
			</Label>
		{/if}
	</CaptureSection>
{/if}
