<!--
@component
What a full-code app's backend function runs: its language, its Hub integration or its kind.
-->
<script lang="ts">
	import { Code2 } from 'lucide-svelte'
	import LanguageIcon from '../common/languageIcons/LanguageIcon.svelte'
	import RunnableIcon from '../RunnableIcon.svelte'
	import { isRunnableByPath } from '../apps/inputType'
	import type { Runnable } from './utils'

	let { runnable, size = 14 }: { runnable: Runnable; size?: number } = $props()
</script>

{#if isRunnableByPath(runnable)}
	<RunnableIcon kind={runnable.runType} path={runnable.path} {size} />
{:else if runnable?.inlineScript?.language}
	<LanguageIcon lang={runnable.inlineScript.language} width={size} height={size} />
{:else}
	<Code2 {size} />
{/if}
