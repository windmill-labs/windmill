<script lang="ts" module>
	let cachedValues: Record<
		string,
		{
			code: string | undefined
			previousCode: string | undefined
			language: ScriptLang | undefined
			lock: string | undefined
			date: string | undefined
			tag: string | undefined
		}
	> = {}
</script>

<script lang="ts">
	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import SourceLoadError, {
		sourceLoadFailure,
		type SourceLoadFailure
	} from '$lib/components/SourceLoadError.svelte'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { ScriptService, type Script, type ScriptLang } from '$lib/gen'
	import { getScriptByPath, scriptLangToEditorLang } from '$lib/scripts'
	import { Loader2 } from 'lucide-svelte'
	import { getContext, untrack, type Snippet } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		path: string
		preloadedScript?: Script
		renderLockfile?: Snippet<[string]>
		hash?: string | undefined
		previousHash?: string | undefined
		showDate?: boolean
		showAllCode?: boolean
		tag?: string | undefined
		language?: ScriptLang | undefined
		showDiff?: boolean
		/** The step header still needs the worker language while the Code tab is closed. */
		visible?: boolean
	}

	let {
		path,
		preloadedScript,
		renderLockfile,
		hash = undefined,
		previousHash = undefined,
		showDate = false,
		showAllCode = $bindable(true),
		tag = $bindable(undefined),
		showDiff = false,
		visible = true,
		language = $bindable(undefined)
	}: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	let opWs = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)

	let code: string | undefined = $state()
	let previousCode: string | undefined = $state()
	let lock: string | undefined = $state(undefined)
	let date: string | undefined = $state(undefined)
	let failure = $state<SourceLoadFailure>()

	function getCachedKey(path: string, hash: string | undefined) {
		return `${opWs}-${path}-${hash ?? ''}`
	}
	function getCachedValues(path: string, hash: string | undefined) {
		const key = getCachedKey(path, hash)
		code = cachedValues[key]?.code
		language = cachedValues[key]?.language
		lock = cachedValues[key]?.lock
		date = cachedValues[key]?.date
		previousCode = cachedValues[key]?.previousCode
		tag = cachedValues[key]?.tag
	}

	getCachedValues(
		untrack(() => path),
		untrack(() => hash)
	)

	async function loadPreviousCode(previousHash: string) {
		try {
			const previousScript = await ScriptService.getScriptByHash({
				workspace: opWs!,
				hash: previousHash
			})
			previousCode = previousScript.content
			const key = getCachedKey(path, previousHash)
			cachedValues[key] = {
				...(cachedValues[key] ?? {}),
				previousCode: previousScript.content
			}
		} catch (e) {
			console.error(e)
		}
	}

	function toggleShowAll() {
		showAllCode = !showAllCode
	}

	async function loadCode(path: string, hash: string | undefined, preloaded?: Script) {
		try {
			failure = undefined
			const script =
				preloaded ??
				(path.startsWith('hub/')
					? await getScriptByPath(path!)
					: hash
						? await ScriptService.getScriptByHash({ workspace: opWs!, hash })
						: await getScriptByPath(path!, opWs))
			code = script.content

			language = script.language
			lock = script.lock
			date = script.created_at
			tag = script.tag
			const key = getCachedKey(path, hash)
			cachedValues[key] = {
				...(cachedValues[key] ?? {}),
				code: script.content,
				language: script.language,
				lock: script.lock,
				date: script.created_at,
				tag: script.tag
			}
		} catch (e) {
			const reason = sourceLoadFailure(e)
			failure = reason === 'missing' && hash ? 'missingVersion' : reason
			console.error(e)
		}
	}

	$effect.pre(() => {
		hash
		preloadedScript
		path && untrack(() => loadCode(path, hash, preloadedScript))
	})
	$effect.pre(() => {
		path && previousHash && untrack(() => loadPreviousCode(previousHash))
	})
</script>

{#if visible}
	<!-- svelte-ignore a11y_no_noninteractive_tabindex (Keyboard users need to scroll the code and lockfile.) -->
	<div
		class="flex flex-col flex-1 min-h-0 min-w-0 h-full overflow-auto p-2"
		role="region"
		aria-label="Script code"
		tabindex="0"
	>
		{#if showDate && date}
			<span class="text-xs text-primary mb-4"><TimeAgo agoOnlyIfRecent {date} /></span>
		{/if}
		{#if tag}
			<div class="text-xs text-primary mb-4">tag: {tag}</div>
		{/if}
		{#if failure}
			<SourceLoadError
				{failure}
				kind={path.startsWith('hub/') ? 'Hub script' : 'script'}
				{path}
				onRetry={() => loadCode(path, hash, preloadedScript)}
			/>
		{:else if showAllCode}
			{#if showDiff}
				{#key (previousCode ?? '') + (code ?? '')}
					{#await import('$lib/components/DiffEditor.svelte')}
						<Loader2 class="animate-spin" />
					{:then Module}
						<Module.default
							open={true}
							className="h-screen"
							readOnly
							automaticLayout
							defaultLang={scriptLangToEditorLang(language)}
							defaultOriginal={previousCode}
							defaultModified={code}
						/>
					{/await}
				{/key}
			{:else}
				<HighlightCode
					{language}
					{code}
					className="whitespace-pre-wrap break-words !max-h-none"
					buttonsOnHover
				/>
			{/if}
		{:else}
			<div class="code-container h-full">
				<HighlightCode {language} code={code?.split('\n').slice(0, 10).join('\n')} />
			</div>
			<button onclick={toggleShowAll}>Show all</button>
		{/if}

		{#if lock}
			{#if renderLockfile}
				{@render renderLockfile(lock)}
			{:else}
				<h3 class="mb-1 mt-6 text-xs font-semibold text-emphasis">Lockfile</h3>
				<pre class="bg-surface-secondary rounded-md text-xs p-2 overflow-x-auto w-full shrink-0"
					>{lock}</pre
				>
			{/if}
		{/if}
	</div>
{/if}

<style>
	.code-container {
		position: relative;
		overflow: hidden;
	}
	.code-container::after {
		content: '';
		position: absolute;
		bottom: 0;
		left: 0;
		right: 0;
		height: 100px;
		background: linear-gradient(to bottom, rgba(255, 255, 255, 0), rgb(var(--color-surface)));
		pointer-events: none;
	}
</style>
