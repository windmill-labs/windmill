<script lang="ts">
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import { Button, Drawer, DrawerContent } from '$lib/components/common'
	import LanguageIcon from '$lib/components/common/languageIcons/LanguageIcon.svelte'
	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import type { PathScript, RawScript, Script } from '$lib/gen'
	import { Expand } from 'lucide-svelte'
	import type { Snippet } from 'svelte'
	import FlowModuleScript from './FlowModuleScript.svelte'

	interface Props {
		script: RawScript | Pick<PathScript, 'type' | 'path'>
		hash?: string
		preloadedScript?: Script
		collapseLockfile?: boolean
		showHeader?: boolean
		expandedHeader?: Snippet
	}

	let {
		script,
		hash,
		preloadedScript,
		collapseLockfile = false,
		showHeader = true,
		expandedHeader
	}: Props = $props()
	let viewer: Drawer | undefined = $state()
	let linkedLanguage = $state<Script['language']>()

	export function getLanguage() {
		return script.type === 'rawscript' ? script.language : linkedLanguage
	}

	export function expand() {
		viewer?.openDrawer()
	}
</script>

{#snippet lockDisclosure(lock: string)}
	<CollapseLink text="Lockfile" class="mt-4 text-secondary">
		<pre class="bg-surface-secondary rounded-md text-xs p-2 overflow-auto w-full">{lock}</pre>
	</CollapseLink>
{/snippet}

{#snippet source(expanded: boolean)}
	{#if showHeader || expanded}
		{@const language = getLanguage()}
		<div class="mb-1 flex justify-between items-center gap-2">
			<div class="flex items-center min-w-0 gap-2">
				<h3 class="font-semibold text-xs text-emphasis">Code</h3>
				{#if language}
					<LanguageIcon lang={language} width={14} height={14} />
				{/if}
			</div>
			{#if !expanded}
				<Button unifiedSize="sm" variant="subtle" onClick={expand} startIcon={{ icon: Expand }}>
					Expand
				</Button>
			{/if}
		</div>
	{/if}
	{#if script.type === 'script'}
		<FlowModuleScript
			path={script.path}
			{hash}
			{preloadedScript}
			bind:language={linkedLanguage}
			renderLockfile={collapseLockfile ? lockDisclosure : undefined}
		/>
	{:else}
		<div class="border p-2 rounded-md bg-surface-input">
			<HighlightCode
				language={script.language}
				code={script.content}
				className={expanded ? '' : 'whitespace-pre-wrap'}
			/>
		</div>
		{#if collapseLockfile}
			{#if script.lock}
				{@render lockDisclosure(script.lock)}
			{/if}
		{:else}
			<h3 class="mb-1 mt-6 text-xs font-semibold text-emphasis">Lockfile</h3>
			{#if script.lock}
				<pre class="bg-surface-input rounded-md border text-xs p-2 overflow-auto w-full"
					>{script.lock}</pre
				>
			{:else}
				<p class="bg-surface-secondary text-xs italic p-2 rounded">
					There is no lockfile for this inline script
				</p>
			{/if}
		{/if}
	{/if}
{/snippet}

<Drawer bind:this={viewer} size="900px">
	<DrawerContent title="Expanded code" on:close={() => viewer?.closeDrawer()}>
		{@render expandedHeader?.()}
		<div class="mt-6">
			{@render source(true)}
		</div>
	</DrawerContent>
</Drawer>

{@render source(false)}
