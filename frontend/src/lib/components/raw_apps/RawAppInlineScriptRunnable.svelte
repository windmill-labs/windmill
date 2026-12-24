<script lang="ts">
	import RawAppRunnablePicker from './RawAppRunnablePicker.svelte'
	import InlineScriptRunnableByPath from '../apps/editor/inlineScriptsPanel/InlineScriptRunnableByPath.svelte'
	import {
		isRunnableByName,
		isRunnableByPath,
		type InlineScript,
		type RunnableWithFields,
		type StaticAppInput,
		type UserAppInput,
		type CtxAppInput
	} from '../apps/inputType'
	import { createEventDispatcher, type Snippet } from 'svelte'
	import RawAppInlineScriptEditor from './RawAppInlineScriptEditor.svelte'
	import { Pane, Splitpanes } from 'svelte-splitpanes'
	import ScriptEditorPanes from '../scriptEditor/ScriptEditorPanes.svelte'
	import HideButton from '../apps/editor/settingsPanel/HideButton.svelte'
	import { Button, Tab, TabContent, Tabs, CopyButton } from '../common'
	import { LanguageIcon } from '../common/languageIcons'
	import DropdownV2 from '../DropdownV2.svelte'
	import { Code2, ExternalLink, Pencil, Play, Trash } from 'lucide-svelte'
	import { SQL_LANGUAGES } from '$lib/infer'
	import RawAppInputsSpecEditor from './RawAppInputsSpecEditor.svelte'
	import SchemaForm from '../SchemaForm.svelte'
	import RunnableJobPanelInner from '../apps/editor/RunnableJobPanelInner.svelte'
	import JobLoader from '../JobLoader.svelte'
	import JobProgressBar from '../jobs/JobProgressBar.svelte'
	import {
		FlowService,
		JobService,
		ScriptService,
		type Job,
		type OpenFlow,
		type ScriptLang
	} from '$lib/gen'
	import { getScriptByPath } from '$lib/scripts'
	import TestButton from '../scriptEditor/TestButton.svelte'
	import { getModifierKey, isHubFlowPath, type Item } from '$lib/utils'
	import type { SourceLoadFailure } from '../SourceLoadError.svelte'
	import { sendUserToast } from '$lib/toast'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'

	const operatingWorkspace = useOperatingWorkspace()
	const operatingUser = useOperatingUser()
	const actingUser = $derived(operatingUser.current)
	let opWs = $derived($operatingWorkspace)

	type RunnableWithInlineScript = RunnableWithFields & {
		inlineScript?: InlineScript & { language: ScriptLang }
		delete_after_secs?: number
		viewer_data_access?: boolean
	}
	export type Runnable = RunnableWithInlineScript | undefined
	interface Props {
		runnable: Runnable
		id: string
		appPath: string
		onEdit: () => void
		args: Record<string, any>
		selectedTab: string
		/** All of the app's runnables, which a test run ships as modules for `./<id>` imports */
		runnables?: Record<string, Runnable>
		/** Identity the test runs as instead of the user (see `appPreviewOnBehalfOf`). */
		previewOnBehalfOf?: string
		lastDeployedCode?: string | undefined
	}

	let {
		runnable = $bindable(),
		id,
		appPath,
		onEdit,
		args = $bindable(),
		selectedTab = $bindable(),
		runnables,
		previewOnBehalfOf
	}: Props = $props()

	const dispatch = createEventDispatcher()

	function fork(inline: Runnable) {
		if (!isRunnableByPath(runnable) || !isRunnableByName(inline)) return
		runnable = {
			...inline,
			name: runnable.name,
			fields: runnable.fields,
			delete_after_secs: runnable.delete_after_secs
		}
	}

	// A SQL argument named after a viewer property is most often a per-viewer filter,
	// which only a ctx field protects. `wmill app lint` warns on the same names.
	const VIEWER_IDENTITY_ARGS = ['username', 'email', 'groups']
	let isSql = $derived(
		isRunnableByName(runnable) && SQL_LANGUAGES.includes(runnable.inlineScript?.language ?? '')
	)

	const kind = $derived(isRunnableByPath(runnable) ? runnable.runType : 'script')
	const isScript = $derived(kind === 'script' || kind === 'hubscript')
	const sourceLabel = $derived(
		kind === 'flow' ? 'Graph' : kind === 'agent' ? 'Details' : 'Code & Test'
	)
	const inputKeys = $derived(Object.keys(runnable?.fields ?? {}))
	const testFormSize = $derived(inputKeys.length ? 40 : 16)
	let headerWidth = $state(0)
	let panes = $state<ScriptEditorPanes>()
	let sourceFailure = $state<SourceLoadFailure>()
	const canToggleTest = $derived(isScript && selectedTab === 'source' && !sourceFailure)
	const reference = $derived(`backend.${id}`)
	const disabledArgs = $derived(
		new Map(
			Object.entries(runnable?.fields ?? {})
				.filter(([, field]) => field.type !== 'user')
				.map(([key, field]) => {
					if (field.type !== 'ctx') return [key, 'Static value']
					return [
						key,
						VIEWER_IDENTITY_ARGS.includes(field.ctx) ? 'From viewer context' : 'From app context'
					]
				})
		)
	)

	let hubFlowPreview: OpenFlow | undefined = $state(undefined)

	function getSchema(runnable: RunnableWithFields) {
		if (isRunnableByPath(runnable)) {
			return runnable.schema
		} else if (isRunnableByName(runnable) && runnable.inlineScript) {
			return runnable.inlineScript.schema
		}
		return {}
	}

	let jobLoader: JobLoader | undefined = $state()
	let testJob: Job | undefined = $state()
	let testIsLoading = $state(false)
	let testAttempted = $state(false)
	let scriptProgress = $state(0)

	// Helper to get actual ctx value for testing
	function getCtxValue(expr: string): any {
		switch (expr) {
			case 'username':
				return actingUser?.username ?? ''
			case 'email':
				return actingUser?.email ?? ''
			case 'groups':
				return actingUser?.groups ?? []
			case 'workspace':
				return opWs ?? ''
			case 'author':
				return actingUser?.email ?? '' // In editor, author is the current user
			default:
				return ''
		}
	}

	let fixedArgs: string[] = []
	function onFieldsChange(fields: Record<string, StaticAppInput | UserAppInput | CtxAppInput>) {
		for (const key of fixedArgs) {
			if (!fields[key] || fields[key].type === 'user') delete args[key]
		}
		fixedArgs = []
		for (const [key, field] of Object.entries(fields)) {
			if (field.type === 'user') continue
			fixedArgs.push(key)
			args[key] =
				field.type === 'static' ? field.value : field.ctx ? getCtxValue(field.ctx) : undefined
		}
	}

	// Captured, since the Test form's fields keep their key events to themselves.
	function onKeyDown(event: KeyboardEvent) {
		if ((event.ctrlKey || event.metaKey) && event.key === 'u' && canToggleTest) {
			event.preventDefault()
			event.stopPropagation()
			panes?.toggleTestPanel()
		}
	}

	async function testPreview() {
		if (!jobLoader || !isRunnableByPath(runnable)) return
		testAttempted = true
		if (runnable.runType == 'flow') {
			if (isHubFlowPath(runnable.path)) {
				if (!hubFlowPreview) {
					sendUserToast('Hub flow preview is still loading', true)
					return
				}
				await jobLoader.runFlowPreview(
					args,
					hubFlowPreview,
					undefined,
					runnable.path,
					previewOnBehalfOf
				)
			} else if (previewOnBehalfOf) {
				// The deployed app runs a path runnable as the app's identity, which a run
				// by path cannot ask for: preview the deployed definition instead.
				const flow = await FlowService.getFlowByPath({ workspace: opWs!, path: runnable.path })
				await jobLoader.runFlowPreview(args, flow, undefined, runnable.path, previewOnBehalfOf)
			} else {
				await jobLoader.runFlowByPath(runnable.path, args)
			}
		} else if (runnable.runType == 'agent') {
			// A turn of the agent as it is deployed, as the editor: the direct run has no way
			// to ask for the app's identity.
			const path = runnable.path
			const { user_message, user_attachments, previous_messages } = args as Record<string, any>
			await jobLoader.abstractRun(() =>
				JobService.runAgent({
					workspace: opWs!,
					path,
					requestBody: { user_message, user_attachments, previous_messages }
				})
			)
		} else if (runnable.runType == 'script' || runnable.runType == 'hubscript') {
			const pinned = runnable.runType == 'script' ? runnable.hash : undefined
			if (pinned && !previewOnBehalfOf) {
				await jobLoader.runScriptByHash(pinned, args)
			} else if (previewOnBehalfOf) {
				const script = pinned
					? await ScriptService.getScriptByHash({ workspace: opWs!, hash: pinned })
					: await getScriptByPath(runnable.path, opWs)
				await jobLoader.runPreview(
					runnable.path,
					script.content,
					script.language,
					args,
					script.tag,
					script.lock,
					script.hash,
					undefined,
					undefined,
					undefined,
					undefined,
					undefined,
					{ onBehalfOf: previewOnBehalfOf }
				)
			} else {
				await jobLoader.runScriptByPath(runnable.path, args)
			}
		}
	}

	$effect(() => {
		onFieldsChange(runnable?.fields ?? {})
	})
</script>

{#if isRunnableByPath(runnable) || (isRunnableByName(runnable) && runnable.inlineScript)}
	{#snippet tabs(
		source: Snippet,
		toolbar: Snippet,
		edits: Item[] = [],
		actions: Item[] = [],
		linkedLanguage?: ScriptLang,
		tools?: Snippet
	)}
		{@const language = isRunnableByName(runnable)
			? runnable.inlineScript?.language
			: linkedLanguage}
		{@const [mainEdit, ...otherEdits] = edits}
		{@const showEdit = headerWidth >= 480 && edits.some((edit) => !edit.disabled)}
		<div class="flex shrink-0 flex-col px-3 pt-2" bind:clientWidth={headerWidth}>
			<div class="flex items-center gap-1 min-w-0">
				{#if language}
					<div class="mr-1.5 shrink-0">
						<LanguageIcon lang={language} width={16} height={16} />
					</div>
				{/if}
				<span class="min-w-0 truncate text-sm font-medium text-emphasis" title={reference}>
					<span class="font-normal text-secondary">backend.</span>{id}
				</span>
				<CopyButton value={reference} title="Copy reference to {reference}" />
				{#if runnable?.name && runnable.name !== id}
					<!-- The function's name only shortens once this has given up all its width. -->
					<span
						class="min-w-0 shrink-[9999] truncate text-xs text-secondary ml-1"
						title="Display name: {runnable.name}"
					>
						{runnable.name}
					</span>
				{/if}
				<div class="ml-auto flex shrink-0 items-center gap-1">
					{#if isRunnableByName(runnable)}
						<div role="group" aria-label="Runtime settings" class="flex items-center gap-1">
							{@render toolbar()}
						</div>
					{/if}
					{#if showEdit}
						<Button
							variant="default"
							unifiedSize="sm"
							startIcon={{ icon: mainEdit.icon }}
							endIcon={mainEdit.href ? { icon: ExternalLink } : undefined}
							disabled={mainEdit.disabled}
							title={mainEdit.disabled ? mainEdit.tooltip : undefined}
							href={mainEdit.href}
							target={mainEdit.href ? '_blank' : undefined}
							onClick={(e) => mainEdit.action?.(e as MouseEvent)}
							dropdownBtnClasses={mainEdit.disabled ? '!text-primary !cursor-pointer' : ''}
							dropdownItems={otherEdits.map((edit) => ({
								label: edit.displayName,
								icon: edit.icon,
								disabled: edit.disabled,
								tooltip: edit.tooltip,
								onClick: (e) => edit.action?.(e as MouseEvent)
							}))}
						>
							{mainEdit.displayName}
						</Button>
					{/if}
					<DropdownV2
						size="sm"
						placement="bottom-end"
						triggerLabel="Function actions"
						items={[
							{ displayName: 'Edit function details', icon: Pencil, action: onEdit },
							...(showEdit ? [] : edits),
							...actions.map((item, i) => (i === 0 ? { ...item, separatorTop: true } : item)),
							{
								displayName: 'Remove from app',
								icon: Trash,
								type: 'delete',
								separatorTop: true,
								action: () => dispatch('delete')
							}
						]}
					/>
				</div>
			</div>
			{#if isRunnableByPath(runnable)}
				{@const scope = runnable.path.startsWith('hub/') ? 'Hub' : 'Linked workspace'}
				<div class="flex items-center gap-2 min-w-0 min-h-5 text-xs text-secondary">
					<span class="shrink-0">{scope} {kind === 'hubscript' ? 'script' : kind}</span>
					{@render toolbar()}
				</div>
			{/if}
		</div>
		<div class="flex flex-col flex-1 min-h-0" role="presentation" onkeydowncapture={onKeyDown}>
			<Tabs bind:selected={selectedTab} wrapperClass="shrink-0">
				<Tab value="source" label={sourceLabel} />
				<Tab value="inputs" label="Inputs" />
				{#if !isScript}
					<Tab value="test" label="Test" />
				{/if}
				{#if selectedTab === 'source'}
					{@render tools?.()}
					{#if canToggleTest && (panes?.isCollapsed() || panes?.isCovering())}
						<div class="mr-2 self-center {tools ? '' : 'ml-auto'}">
							{#if panes.isCovering()}
								<Button
									variant="default"
									unifiedSize="sm"
									startIcon={{ icon: Code2 }}
									title={`Back to code (${getModifierKey()}U)`}
									onClick={() => panes?.toggleTestPanel()}
								>
									Back to code
								</Button>
							{:else}
								{@render testToggle(true)}
							{/if}
						</div>
					{/if}
				{/if}
				{#snippet content()}
					<TabContent value="source" alwaysMounted class="flex flex-col flex-1 min-h-0">
						{#if isScript && isRunnableByPath(runnable)}
							<ScriptEditorPanes
								bind:this={panes}
								collapseWhenNarrow
								testPanelCollapsed={!!sourceFailure}
								codePane={source}
								testPane={testPanel}
							/>
						{:else}
							{@render source()}
						{/if}
					</TabContent>
					{#if !isScript}
						<TabContent value="test" class="flex-1 min-h-0">
							{@render testPanel()}
						</TabContent>
					{/if}
					<TabContent value="inputs" class="flex-1 min-h-0 overflow-y-auto p-3">
						{#if runnable?.fields && inputKeys.length}
							<RawAppInputsSpecEditor
								bind:fields={runnable.fields}
								schema={getSchema(runnable)}
								allowTypeChange={kind !== 'agent'}
								suggestContextFor={isSql ? VIEWER_IDENTITY_ARGS : []}
							/>
						{:else}
							<div class="text-secondary text-xs">No inputs</div>
						{/if}
					</TabContent>
				{/snippet}
			</Tabs>
		</div>
	{/snippet}
	{#if isRunnableByName(runnable) && runnable.inlineScript}
		<RawAppInlineScriptEditor
			{tabs}
			on:createScriptFromInlineScript={() => dispatch('createScriptFromInlineScript', runnable)}
			{id}
			{runnables}
			{previewOnBehalfOf}
			{disabledArgs}
			bind:args
			bind:inlineScript={runnable.inlineScript}
			bind:fields={runnable.fields}
			bind:delete_after_secs={runnable.delete_after_secs}
			bind:viewer_data_access={runnable.viewer_data_access}
			bind:panes
			path={appPath}
		/>
	{:else if isRunnableByPath(runnable)}
		<JobLoader
			noCode={true}
			workspaceOverride={opWs}
			bind:scriptProgress
			bind:this={jobLoader}
			bind:isLoading={testIsLoading}
			bind:job={testJob}
		/>
		<InlineScriptRunnableByPath
			rawAppTabs={tabs}
			bind:runnable
			bind:fields={runnable.fields}
			bind:hubFlowPreview
			bind:sourceFailure
			on:delete={() => dispatch('delete')}
			on:fork={(e) => fork(e.detail)}
			{id}
		/>
	{/if}
{:else}
	<div class="flex items-center gap-2 p-3" id="app-editor-empty-runnable">
		<RawAppRunnablePicker
			id="choose-backend-source"
			label="Choose source"
			onPick={(source) => {
				runnable = { ...source, name: runnable?.name || id }
			}}
		/>
		<Button variant="subtle" unifiedSize="sm" onClick={() => dispatch('delete')}>
			Remove from app
		</Button>
	</div>
{/if}

{#snippet testToggle(hidden: boolean)}
	<HideButton
		{hidden}
		panelName="Test"
		variant={hidden ? 'accent-secondary' : 'subtle'}
		shortcut="U"
		customHiddenIcon={{ icon: Play }}
		on:click={() => panes?.toggleTestPanel()}
	/>
{/snippet}

{#snippet testPanel()}
	<Splitpanes horizontal class="h-full">
		<Pane size={testFormSize}>
			<div class="px-4 pt-1 h-full overflow-auto">
				<div class="mx-auto flex items-center justify-center flex-wrap gap-x-3 min-h-9">
					{#if isScript && !panes?.isCovering()}
						{@render testToggle(false)}
					{/if}
					<TestButton
						isLoading={testIsLoading}
						onTest={testPreview}
						onCancel={() => jobLoader?.cancelJob()}
					/>
					{#if isRunnableByPath(runnable) && !runnable.path.startsWith('hub/')}
						<span class="text-2xs text-secondary">
							{isScript && runnable.hash ? 'Runs the locked version' : `Runs the deployed ${kind}`}
						</span>
					{/if}
				</div>
				<SchemaForm
					on:keydownCmdEnter={testPreview}
					workspace={opWs}
					{disabledArgs}
					deferRequiredErrors={!testAttempted}
					compact
					schema={runnable ? getSchema(runnable) : {}}
					bind:args
				/>
			</div>
		</Pane>
		<Pane size={100 - testFormSize}>
			<div class="flex flex-col h-full min-h-0">
				{#if scriptProgress}
					<JobProgressBar job={testJob} {scriptProgress} compact />
				{/if}
				<div class="min-h-0 grow">
					<RunnableJobPanelInner frontendJob={false} {testJob} {testIsLoading} />
				</div>
			</div>
		</Pane>
	</Splitpanes>
{/snippet}
