<script lang="ts">
	import { Button } from './common'
	import { Download, InfoIcon, ClipboardCopy, Expand } from 'lucide-svelte'
	import Popover from './Popover.svelte'
	import { copyToClipboard } from '$lib/utils'
	import { downloadViaClient, shouldDownloadViaClient } from '$lib/utils/downloadFile'
	import { appendViewToken } from '$lib/viewToken'
	import { apiPath } from '$lib/apiPathParams'
	import type { DisplayResultUi } from './custom_ui'
	import { createEventDispatcher } from 'svelte'

	interface Props {
		customUi?: DisplayResultUi | undefined
		filename?: string | undefined
		workspaceId?: string | undefined
		jobId?: string | undefined
		nodeId?: string | undefined
		result: any
		disableTooltips?: boolean
		disableExpand?: boolean
	}

	let {
		customUi = undefined,
		filename = undefined,
		workspaceId = undefined,
		jobId = undefined,
		nodeId = undefined,
		result,
		disableTooltips = false,
		disableExpand = false
	}: Props = $props()

	const dispatch = createEventDispatcher()

	function toJsonStr(result: any) {
		try {
			return JSON.stringify(result ?? null, null, 4) ?? 'null'
		} catch (e) {
			return 'error stringifying object: ' + e.toString()
		}
	}

	let resultApiPath = $derived(
		workspaceId && jobId
			? appendViewToken(
					nodeId
						? apiPath`/w/${workspaceId}/jobs/result_by_id/${jobId}/${nodeId}`
						: apiPath`/w/${workspaceId}/jobs_u/completed/get_result/${jobId}`
				)
			: undefined
	)
	const resultDocs = 'https://www.windmill.dev/docs/core_concepts/rich_display_rendering'
	let downloadName = $derived(`${filename ?? 'result'}.json`)
</script>

<div class="flex items-center gap-0.5 text-primary z-10">
	{#if customUi?.disableDownload !== true}
		{@const client = resultApiPath && shouldDownloadViaClient()}
		<Button
			variant="subtle"
			unifiedSize="xs"
			iconOnly
			btnClasses="min-h-6 min-w-6"
			startIcon={{ icon: Download }}
			title="Download result"
			aria-label="Download result"
			download={client ? undefined : downloadName}
			onClick={client ? () => downloadViaClient(resultApiPath!, downloadName) : undefined}
			href={client
				? undefined
				: resultApiPath
					? `/api${resultApiPath}`
					: `data:text/json;charset=utf-8,${encodeURIComponent(toJsonStr(result))}`}
		/>
	{/if}
	{#if disableTooltips !== true}
		<Popover notClickable documentationLink={resultDocs}>
			{#snippet text()}
				A step can return a table, chart or other formatted result.
			{/snippet}
			<Button
				unifiedSize="xs"
				variant="subtle"
				iconOnly
				btnClasses="min-h-6 min-w-6"
				startIcon={{ icon: InfoIcon }}
				href={resultDocs}
				target="_blank"
				rel="noopener noreferrer"
				aria-label="Open result formatting documentation in a new tab"
				title="About result formatting"
			/>
		</Popover>
	{/if}
	<Button
		unifiedSize="xs"
		variant="subtle"
		iconOnly
		btnClasses="min-h-6 min-w-6"
		startIcon={{ icon: ClipboardCopy }}
		aria-label="Copy result as JSON"
		title="Copy result as JSON"
		onClick={() => copyToClipboard(toJsonStr(result))}
	/>
	{#if !disableExpand}
		<Button
			unifiedSize="xs"
			variant="subtle"
			iconOnly
			btnClasses="min-h-6 min-w-6"
			startIcon={{ icon: Expand }}
			aria-label="Expand result"
			title="Expand result"
			onClick={() => dispatch('open-drawer')}
		/>
	{/if}
</div>
