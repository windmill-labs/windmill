<script lang="ts">
	import Label from '$lib/components/Label.svelte'
	import { base32 } from 'rfc4648'
	import ClipboardPanel from '../../details/ClipboardPanel.svelte'
	import CaptureSection, { type CaptureInfo } from '../CaptureSection.svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		path: string
		emailDomain?: string | null
		captureInfo?: CaptureInfo | undefined
		captureLoading?: boolean
	}

	let {
		path,
		emailDomain,
		captureInfo = undefined,
		captureLoading = false
	}: Props = $props()

	function getCaptureEmail() {
		const cleanedPath = path.replaceAll('/', '.')
		const plainPrefix = `capture+${$operatingWorkspace}+${(captureInfo?.isFlow ? 'flow.' : '') + cleanedPath}`
		const encodedPrefix = base32
			.stringify(new TextEncoder().encode(plainPrefix), {
				pad: false
			})
			.toLowerCase()
		return `${encodedPrefix}@${emailDomain}`
	}

	let captureEmail = $derived(getCaptureEmail())
</script>

{#if captureInfo}
	<CaptureSection
		captureType="default_email"
		disabled={false}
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
