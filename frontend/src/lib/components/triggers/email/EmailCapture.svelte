<script lang="ts">
	import Label from '$lib/components/Label.svelte'
	// import { page } from '$app/state'
	import type { CaptureInfo } from '../CaptureSection.svelte'
	import CaptureSection from '../CaptureSection.svelte'
	import { fade } from 'svelte/transition'
	import ClipboardPanel from '$lib/components/details/ClipboardPanel.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		local_part: string | undefined
		emailDomain: string | null | undefined
		captureInfo?: CaptureInfo | undefined
		isValid?: boolean | undefined
		hasPreprocessor?: boolean
		isFlow?: boolean
		captureLoading?: boolean
	}

	let {
		local_part,
		emailDomain,
		captureInfo = undefined,
		isValid = undefined,
		hasPreprocessor = false,
		isFlow = false,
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
		on:testWithArgs
		{hasPreprocessor}
		{isFlow}
	>
		{#snippet description()}
			{#if captureInfo.active}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Send an email to the test address below to simulate an email trigger.
				</p>
			{:else}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Start capturing to listen to email events on this test address.
				</p>
			{/if}
		{/snippet}
		{#if emailDomain !== null}
			<Label label="Test email address" disabled={!captureInfo.active}>
				<ClipboardPanel content={captureEmail} disabled={!captureInfo.active} />
			</Label>
		{/if}
	</CaptureSection>
{/if}
