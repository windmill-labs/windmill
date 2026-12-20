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
		path?: string
		runnableArgs: any
		captureInfo?: CaptureInfo | undefined
		captureLoading?: boolean
	}

	let { path = '', runnableArgs, captureInfo = undefined, captureLoading = false }: Props = $props()

	let cleanedRunnableArgs = $derived(
		isObject(runnableArgs) && 'wm_trigger' in runnableArgs
			? Object.fromEntries(Object.entries(runnableArgs).filter(([key]) => key !== 'wm_trigger'))
			: runnableArgs
	)

	let captureUrl = $derived(
		`${location.origin}/api/w/${encodePathParam('workspace', $operatingWorkspace ?? '')}/capture_u/webhook/${
			captureInfo?.isFlow ? 'flow' : 'script'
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
	>
		{#snippet description()}
			Send a POST request to this test URL while listening.
		{/snippet}
		<Url label="Test URL" url={captureUrl} />

		{#if captureInfo.active}
			<div in:fade={{ duration: 100 }}>
				<Label label="Example cURL">
					<CopyableCodeBlock code={captureCurlCode()} language={bash} />
				</Label>
			</div>
		{/if}
	</CaptureSection>
{/if}
