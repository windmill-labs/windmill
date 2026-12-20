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
		captureLoading?: boolean
	}

	let {
		route_path,
		http_method,
		captureInfo = undefined,
		runnableArgs = {},
		isValid = undefined,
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
		isObject(runnableArgs) && 'wm_trigger' in runnableArgs
			? Object.fromEntries(Object.entries(runnableArgs).filter(([key]) => key !== 'wm_trigger'))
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
	>
		{#snippet description()}
			Send a {(http_method ?? 'post').toUpperCase()} request to this test URL while listening.
		{/snippet}

		<Url url={captureURL} label="Test URL" />

		{#if captureInfo.active}
			<div in:fade={{ duration: 100 }}>
				<Label label="Example cURL">
					<CopyableCodeBlock
						code={`curl \\
-X ${(http_method ?? 'post').toUpperCase()} ${captureURL} \\
-H 'Content-Type: application/json' \\
-d '${JSON.stringify(cleanedRunnableArgs ?? {}, null, 2)}'`}
						language={bash}
					/>
				</Label>
			</div>
		{/if}
	</CaptureSection>
{/if}
