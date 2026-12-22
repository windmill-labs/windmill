<script lang="ts">
	import { encodePathParam } from '$lib/apiPathParams'
	import Label from '../../Label.svelte'
	import bash from 'svelte-highlight/languages/bash'
	import { isObject } from '$lib/utils'
	import CopyableCodeBlock from '../../details/CopyableCodeBlock.svelte'
	import CaptureSection, { type CaptureInfo } from '../CaptureSection.svelte'
	import { Url } from '$lib/components/common'
	import { fade } from 'svelte/transition'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		isFlow?: boolean
		path?: string
		runnableArgs: any
		captureInfo?: CaptureInfo | undefined
		hasPreprocessor?: boolean
		captureLoading?: boolean
	}

	let {
		isFlow = false,
		path = '',
		runnableArgs,
		captureInfo = undefined,
		hasPreprocessor = false,
		captureLoading = false
	}: Props = $props()

	let cleanedRunnableArgs = $derived(
		isObject(runnableArgs)
			? Object.fromEntries(
					Object.entries(runnableArgs).filter(
						([key]) => key !== 'wm_trigger' && key !== 'wm_event_meta'
					)
				)
			: runnableArgs
	)

	let captureUrl = $derived(
		`${location.origin}/api/w/${encodePathParam('workspace', $operatingWorkspace ?? '')}/capture_u/webhook/${
			isFlow ? 'flow' : 'script'
		}/${path}`
	)

	function captureCurlCode() {
		return `curl \\
-X POST ${captureUrl} \\
-H 'Content-Type: application/json' \\
-d '${JSON.stringify(cleanedRunnableArgs ?? {}, null, 2)}'`
	}
</script>

{#if captureInfo}
	<CaptureSection
		{captureInfo}
		disabled={false}
		on:captureToggle
		captureType="webhook"
		{captureLoading}
		on:applyArgs
		on:updateSchema
		on:addPreprocessor
		on:testWithArgs
		{isFlow}
		{hasPreprocessor}
	>
		{#snippet description()}
			{#if captureInfo.active}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Send a POST request to the URL below to simulate a webhook event.
				</p>
			{:else}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Start capturing to listen to webhook events on this test URL.
				</p>
			{/if}
		{/snippet}
		<Url label="Test URL" url={captureUrl} />

		<Label label="Example cURL" disabled={!captureInfo.active}>
			<CopyableCodeBlock code={captureCurlCode()} language={bash} disabled={!captureInfo.active} />
		</Label>
	</CaptureSection>
{/if}
