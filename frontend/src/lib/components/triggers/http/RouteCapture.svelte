<script lang="ts">
	import { encodePathParam } from '$lib/apiPathParams'
	import Label from '$lib/components/Label.svelte'
	import CopyableCodeBlock from '$lib/components/details/CopyableCodeBlock.svelte'
	import { bash } from 'svelte-highlight/languages'
	// import { page } from '$app/state'
	import type { CaptureInfo } from '../CaptureSection.svelte'
	import CaptureSection from '../CaptureSection.svelte'
	import { isObject } from '$lib/utils'
	import { Url } from '$lib/components/common'
	import { fade } from 'svelte/transition'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	interface Props {
		route_path: string | undefined
		http_method: 'get' | 'post' | 'put' | 'patch' | 'delete' | undefined
		captureInfo?: CaptureInfo | undefined
		runnableArgs?: any
		isValid?: boolean | undefined
		hasPreprocessor?: boolean
		isFlow?: boolean
		captureLoading?: boolean
	}

	let {
		route_path,
		http_method,
		captureInfo = undefined,
		runnableArgs = {},
		isValid = undefined,
		hasPreprocessor = false,
		isFlow = false,
		captureLoading = false
	}: Props = $props()
	const operatingWorkspace = useOperatingWorkspace()
	const wsId = $derived($operatingWorkspace)

	let captureURL = $derived(
		`${location.origin}/api/w/${encodePathParam('workspace', wsId ?? '')}/capture_u/http/${
			captureInfo?.isFlow ? 'flow' : 'script'
		}/${captureInfo?.path.replaceAll('/', '.')}/${route_path ?? ''}`
	)
	let cleanedRunnableArgs = $derived(
		isObject(runnableArgs)
			? Object.fromEntries(
					Object.entries(runnableArgs).filter(
						([key]) => key !== 'wm_trigger' && key !== 'wm_event_meta'
					)
				)
			: runnableArgs
	)
</script>

{#if captureInfo}
	<CaptureSection
		captureType="http"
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
					Send a POST request to the URL below to simulate a http event.
				</p>
			{:else}
				<p in:fade={{ duration: 100, delay: 50 }} out:fade={{ duration: 50 }}>
					Start capturing to listen to HTTP requests on this test URL.
				</p>
			{/if}
		{/snippet}

		<Url url={captureURL} label="Test URL" />

		<Label label="Example cURL" disabled={!captureInfo.active}>
			<CopyableCodeBlock
				disabled={!captureInfo.active}
				code={`curl \\
-X ${(http_method ?? 'post').toUpperCase()} ${captureURL} \\
-H 'Content-Type: application/json' \\
-d '${JSON.stringify(cleanedRunnableArgs ?? {}, null, 2)}'`}
				language={bash}
			/>
		</Label>
	</CaptureSection>
{/if}
