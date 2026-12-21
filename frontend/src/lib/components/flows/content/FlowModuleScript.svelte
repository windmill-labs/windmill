<script lang="ts" module>
	let cachedValues: Record<
		string,
		{
			code: string | undefined
			previousCode: string | undefined
			language: ScriptLang | undefined
			lock: string | undefined
			date: string | undefined
			notFound: boolean
			tag: string | undefined
			fromDraft?: boolean
		}
	> = {}
</script>

<script lang="ts">
	import HighlightCode from '$lib/components/HighlightCode.svelte'
	import TimeAgo from '$lib/components/TimeAgo.svelte'
	import { ScriptService, type ScriptLang } from '$lib/gen'
	import { getScriptByPath, scriptLangToEditorLang } from '$lib/scripts'
	import { Loader2 } from 'lucide-svelte'
	import { getContext, untrack } from 'svelte'
	import type { FlowEditorContext } from '../types'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { ownScriptDraft } from '../linkedDrafts.svelte'
	import { Badge } from '$lib/components/common'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		path: string
		hash?: string | undefined
		previousHash?: string | undefined
		showDate?: boolean
		showAllCode?: boolean
		tag?: string | undefined
		language?: ScriptLang | undefined
		showDiff?: boolean
		/** Show the user's own draft, which test runs of this step use. */
		draft?: boolean
		/** Changes when the draft may have, to read it again. */
		draftVersion?: number
		/** The step header still needs the worker language while the Code tab is closed. */
		visible?: boolean
	}

	let {
		path,
		hash = undefined,
		previousHash = undefined,
		showDate = false,
		showAllCode = $bindable(true),
		tag = $bindable(undefined),
		showDiff = false,
		visible = true,
		language = $bindable(undefined),
		draft = false,
		draftVersion = undefined
	}: Props = $props()

	const flowEditorContext = getContext<FlowEditorContext>('FlowEditorContext')
	let opWs = $derived(flowEditorContext?.opWorkspace?.() ?? $operatingWorkspace)

	let code: string | undefined = $state()
	let previousCode: string | undefined = $state()
	let lock: string | undefined = $state(undefined)
	let date: string | undefined = $state(undefined)
	let notFound = $state(false)
	let fromDraft = $state(false)

	function getCachedKey(path: string, hash: string | undefined) {
		return `${opWs}-${path}-${hash ?? ''}${draft ? '-draft' : ''}`
	}
	function getCachedValues(path: string, hash: string | undefined) {
		const key = getCachedKey(path, hash)
		code = cachedValues[key]?.code
		language = cachedValues[key]?.language
		lock = cachedValues[key]?.lock
		date = cachedValues[key]?.date
		previousCode = cachedValues[key]?.previousCode
		tag = cachedValues[key]?.tag
		notFound = cachedValues[key]?.notFound ?? false
		fromDraft = cachedValues[key]?.fromDraft ?? false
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

	// Loads overlap when the badge arrives after the deployed code was requested: only the last
	// one may write, or a late deployed answer would show under the draft's label.
	let loadSeq = 0
	async function loadCode(path: string, hash: string | undefined) {
		const seq = ++loadSeq
		try {
			notFound = false
			const own = draft ? await ownScriptDraft(path, opWs!).catch(() => undefined) : undefined
			if (seq !== loadSeq) return
			if (own) {
				code = own.content
				language = own.language
				lock = undefined
				date = undefined
				tag = own.tag
				fromDraft = true
				cachedValues[getCachedKey(path, hash)] = {
					code: own.content,
					previousCode: undefined,
					language: own.language,
					lock: undefined,
					date: undefined,
					notFound: false,
					tag: own.tag,
					fromDraft: true
				}
				return
			}
			fromDraft = false
			const script = path.startsWith('hub/')
				? await getScriptByPath(path!)
				: hash
					? await ScriptService.getScriptByHash({ workspace: opWs!, hash })
					: await getScriptByPath(path!, opWs)
			if (seq !== loadSeq) return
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
				tag: script.tag,
				fromDraft: false
			}
		} catch (e) {
			if (seq !== loadSeq) return
			notFound = true
			console.error(e)
		}
	}

	$effect.pre(() => {
		hash
		draft
		if (draft) draftVersion
		path && untrack(() => loadCode(path, hash))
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
		{#if fromDraft}
			<div class="mb-2"><Badge small color="indigo">Draft</Badge></div>
		{/if}
		{#if tag}
			<div class="text-xs text-primary mb-4">tag: {tag}</div>
		{/if}
		{#if notFound}
			<div class="text-red-400">script not found at {path} in workspace {opWs}</div>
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
				<HighlightCode {language} {code} className="!max-h-none" />
			{/if}
		{:else}
			<div class="code-container h-full">
				<HighlightCode {language} code={code?.split('\n').slice(0, 10).join('\n')} />
			</div>
			<button onclick={toggleShowAll}>Show all</button>
		{/if}

		{#if lock}
			<h3 class="mb-2 mt-6">Lock</h3>
			<pre class="shrink-0 bg-surface-secondary text-xs p-2 overflow-x-auto w-full">{lock}</pre>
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
