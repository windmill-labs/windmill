<script lang="ts">
	import type { Snippet } from 'svelte'
	import { deepEqual } from 'fast-equals'
	import { Paintbrush } from 'lucide-svelte'
	import { getModifierKey, msToCompactDuration } from '$lib/utils'
	import type { Schema } from '$lib/common'
	import type { ScriptLang } from '$lib/gen'
	import type Editor from '../Editor.svelte'
	import ScriptEditor from '../ScriptEditor.svelte'
	import type ScriptEditorPanes from '../scriptEditor/ScriptEditorPanes.svelte'
	import type { InlineScript, StaticAppInput, UserAppInput, CtxAppInput } from '../apps/inputType'
	import CacheTtlPopup from '../apps/editor/inlineScriptsPanel/CacheTtlPopup.svelte'
	import TagPopup from '../apps/editor/inlineScriptsPanel/TagPopup.svelte'
	import { computeFields } from '../apps/editor/inlineScriptsPanel/utils'
	import { Button } from '../common'
	import DeleteAfterUsePopup from './DeleteAfterUsePopup.svelte'
	import ViewerDataAccessPopup from './ViewerDataAccessPopup.svelte'
	import { rawAppPreviewModules, type Runnable } from './utils'

	interface Props {
		tabs: Snippet<[source: Snippet, controls: Snippet]>
		inlineScript: InlineScript & { language: ScriptLang }
		id: string
		fields?: Record<string, StaticAppInput | UserAppInput | CtxAppInput>
		path: string
		args: Record<string, any>
		disabledArgs: ReadonlyMap<string, string>
		runnables?: Record<string, Runnable>
		previewOnBehalfOf?: string
		delete_after_secs?: number
		viewer_data_access?: boolean
		panes?: ScriptEditorPanes
	}

	let {
		tabs,
		inlineScript = $bindable(),
		id,
		fields = $bindable(),
		path,
		args = $bindable(),
		disabledArgs,
		runnables,
		previewOnBehalfOf,
		delete_after_secs = $bindable(),
		viewer_data_access = $bindable(),
		panes = $bindable()
	}: Props = $props()

	let editor: Editor | undefined = $state()

	// The asset parser misses a chained `wmill.datatable('x')`...``, so the source is matched too.
	const readsData = $derived(
		(inlineScript?.assets?.some((a) => ['datatable', 'ducklake', 's3object'].includes(a.kind)) ??
			false) ||
			/datatable\s*\(|datatable:\/\/|s3:\/\/|s3_?file|S3Object/i.test(inlineScript?.content ?? '')
	)

	function setCode(code: string) {
		if (inlineScript.content === code) return
		inlineScript.content = code
		inlineScript.lock = undefined
	}

	/** The look a runtime setting's button shares with `DeleteAfterUsePopup`: bordered when set. */
	function settingButton(on: boolean) {
		return {
			variant: on ? ('default' as const) : ('subtle' as const),
			selected: on,
			unifiedSize: 'sm' as const,
			btnClasses: ''
		}
	}

	function syncFields(schema: Schema) {
		const next = computeFields(schema, true, fields ?? {}, { preserveSources: true })
		if (!deepEqual(fields, next)) fields = next
	}
</script>

{#if inlineScript}
	<div class="h-full w-full min-w-0 flex flex-col">
		{@render tabs(source, controls)}
	</div>
{/if}

{#snippet controls()}
	{#if readsData || viewer_data_access}
		<ViewerDataAccessPopup bind:viewer_data_access />
	{/if}
	<TagPopup bind:tag={inlineScript.tag} btnProps={settingButton(!!inlineScript.tag)} />
	<CacheTtlPopup
		bind:cache_ttl={inlineScript.cache_ttl}
		btnProps={{
			...settingButton(!!inlineScript.cache_ttl),
			title: inlineScript.cache_ttl
				? `Results cached for ${msToCompactDuration(inlineScript.cache_ttl * 1000)}`
				: 'Cache settings'
		}}
	/>
	<DeleteAfterUsePopup bind:delete_after_secs />
{/snippet}

{#snippet source()}
	<ScriptEditor
		lang={inlineScript.language}
		path={path + '/' + id}
		tag={undefined}
		bind:code={() => inlineScript.content, setCode}
		bind:schema={inlineScript.schema}
		bind:assets={inlineScript.assets}
		bind:editor
		bind:panes
		bind:args
		{previewOnBehalfOf}
		rawApp={{
			path,
			id,
			disabledArgs,
			viewerDataAccess: viewer_data_access,
			previewModules: () => runnables && rawAppPreviewModules(runnables, id),
			onSchema: syncFields
		}}
		edit={false}
		on:createScriptFromInlineScript
		noHistory
		noSyncFromGithub
		showCaptures={false}
		customUi={{
			previewPanel: {
				disableHistory: true,
				disableTriggerButton: true,
				disableJsonView: true
			}
		}}
	>
		{#snippet editorBarRight()}
			<Button
				title={`Format (${getModifierKey()}S)`}
				aria-label="Format"
				variant="subtle"
				unifiedSize="sm"
				onClick={() => editor?.format()}
				startIcon={{ icon: Paintbrush }}
				iconOnly
			/>
		{/snippet}
	</ScriptEditor>
{/snippet}
