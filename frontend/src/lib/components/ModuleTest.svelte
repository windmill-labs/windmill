<script lang="ts">
	import {
		DraftService,
		FlowService,
		ScriptService,
		type AiAgent,
		type Script,
		type AiDecision,
		type FlowModule,
		type InputTransform,
		type Job
	} from '$lib/gen'
	import { getScriptByPath } from '$lib/scripts'
	import { getContext, untrack } from 'svelte'
	import { draftableScriptPath } from './flows/linkedDrafts.svelte'
	import type { FlowEditorContext } from './flows/types'
	import JobLoader, { type Callbacks } from './JobLoader.svelte'
	import { getStepHistoryLoaderContext } from './stepHistoryLoader.svelte'
	import { loadSchemaFromModule } from './flows/flowInfers'
	import {
		inlineAgentDraft,
		loadLinkedAgentDrafts,
		normalizeAgentRef,
		type LinkedAgentDraft
	} from './flows/linkedAgentDrafts'
	import { AGENT_LINKED_STEP_KEYS } from './flows/agentResourceUtils'
	import { AGENT_OVERRIDE_KEYS, agentTestInputTransforms } from './flows/agentFormFields'
	import { sendUserToast } from '$lib/toast'
	import { quickjsReady } from '$lib/utils/quickjsEval.svelte'
	import {
		useOperatingUser,
		useOperatingWorkspace
	} from '$lib/components/operatingWorkspace.svelte'
	import { previewOnBehalfOf } from '$lib/utils/previewOnBehalfOf'

	const operatingWorkspace = useOperatingWorkspace()

	interface Props {
		mod: FlowModule
		testJob?: Job | undefined
		testIsLoading?: boolean
		noEditor?: boolean
		scriptProgress?: any
		onJobDone?: () => void
	}

	let {
		mod,
		testJob = $bindable(undefined),
		testIsLoading = $bindable(false),
		noEditor = false,
		scriptProgress = $bindable(undefined),
		onJobDone
	}: Props = $props()

	const {
		flowStore,
		flowStateStore,
		pathStore,
		stepsInputArgs,
		previewArgs,
		modulesTestStates,
		devTempScriptRefs,
		opWorkspace
	} = getContext<FlowEditorContext>('FlowEditorContext')

	let previewBase = $derived($pathStore ?? '')
	const operatingUser = useOperatingUser()
	// A step runs as the flow does, so its test does too; a workspace script with its own
	// `on_behalf_of` runs as that instead, in the flow as here.
	let onBehalfOf = $derived(
		previewOnBehalfOf(
			operatingUser.current,
			flowStore?.val?.on_behalf_of,
			flowStore?.val?.on_behalf_of_email
		)
	)

	// Acting workspace when the flow editor runs in an AI session; else the nav workspace.
	let opWs = $derived(opWorkspace?.() ?? $operatingWorkspace)

	let jobLoader: JobLoader | undefined = $state(undefined)
	let jobProgressReset: () => void = () => {}
	let stepHistoryLoader = getStepHistoryLoaderContext()

	// Every explicit run re-evaluates the args with errors surfaced. The reactive evaluations
	// that follow each flow edit stay quiet, so without this a failing expression is silently
	// `undefined` in what the run is built from. Manually edited args are preserved across the
	// refresh by `initializeFromSchema`.
	export async function runTestWithStepArgs() {
		await quickjsReady()
		stepsInputArgs?.updateStepArgs(
			mod.id,
			flowStateStore.val,
			flowStore?.val,
			previewArgs?.val,
			true
		)
		runTest(stepsInputArgs.getStepArgs(mod.id))
	}

	// A step's timeout is an InputTransform. Only a static numeric value can be applied
	// to a single-step preview; dynamic expressions are evaluated server-side and only
	// take effect when running the full flow.
	function staticTimeout(timeout: FlowModule['timeout']): number | undefined {
		if (timeout?.type === 'static' && typeof timeout.value === 'number') {
			return timeout.value
		}
		return undefined
	}

	export async function runTest(args: any) {
		// Not defined if JobProgressBar not loaded
		if (jobProgressReset) jobProgressReset()
		if (modulesTestStates.states[mod.id]) {
			modulesTestStates.states[mod.id].cancel = async () => {
				await jobLoader?.cancelJob()
				modulesTestStates.states[mod.id].testJob = undefined
			}
			modulesTestStates.runTestCb?.(mod.id)
		}

		const val = mod.value
		const timeout = staticTimeout(mod.timeout)
		// let jobId: string | undefined = undefined
		let callbacks: Callbacks = {
			done: (x) => {
				jobDone(x)
			}
		}
		if (val.type == 'rawscript') {
			await jobLoader?.runPreview(
				// An empty base stays empty: `'' + '/' + id` is an absolute path, which
				// `require_path_read_access_for_preview` rejects outright. A flow with no path yet
				// previews unnamed instead.
				val.path ?? (previewBase ? previewBase + '/' + mod.id : ''),
				val.content,
				val.language,
				mod.id === 'preprocessor' ? { _ENTRYPOINT_OVERRIDE: 'preprocessor', ...args } : args,
				flowStore?.val?.tag ?? val.tag,
				undefined,
				undefined,
				callbacks,
				previewBase,
				undefined,
				devTempScriptRefs?.(),
				timeout,
				{ onBehalfOf }
			)
		} else if (val.type == 'script') {
			// As a flow test does (`use_drafts`), whether or not the badges have loaded yet. A codebase or
			// multi-file draft runs the deployed version there too (`script_code`).
			const draftPath = draftableScriptPath(mod)
			const ownDraft = draftPath
				? ((await DraftService.getOwnDraft({ workspace: opWs!, kind: 'script', path: draftPath }))
						?.value as
						| {
								content?: string
								language?: Script['language']
								tag?: string
								codebase?: string
								modules?: Record<string, unknown>
						  }
						| undefined)
				: undefined
			const draft =
				ownDraft && !ownDraft.codebase && Object.keys(ownDraft.modules ?? {}).length === 0
					? ownDraft
					: undefined
			// Read for its run-as identity only when a draft stands in, and a draft may have nothing deployed.
			const script = val.hash
				? await ScriptService.getScriptByHash({ workspace: opWs!, hash: val.hash })
				: draft
					? await getScriptByPath(val.path, opWs).catch(() => undefined)
					: await getScriptByPath(val.path, opWs)
			await jobLoader?.runPreview(
				val.path,
				draft?.content ?? script?.content ?? '',
				(draft?.language ?? script?.language)!,
				mod.id === 'preprocessor' ? { _ENTRYPOINT_OVERRIDE: 'preprocessor', ...args } : args,
				flowStore?.val?.tag ?? (val.tag_override ? val.tag_override : (draft?.tag ?? script?.tag)),
				draft ? undefined : script?.lock,
				draft ? undefined : (val.hash ?? script?.hash),
				callbacks,
				previewBase,
				undefined,
				undefined,
				timeout,
				{
					onBehalfOf:
						previewOnBehalfOf(
							operatingUser.current,
							script?.on_behalf_of,
							script?.on_behalf_of_email
						) ?? onBehalfOf
				}
			)
		} else if (val.type == 'flow') {
			// Routed as a run routes the step (`resolve_flow_step_tag`): a parent on a tag of its own
			// imposes it, unless it preserves step tags and the step has one.
			const ownParentTag = flowStore?.val?.tag
			const parentTag =
				ownParentTag && ownParentTag !== 'flow' && ownParentTag !== `flow-${opWs}`
					? ownParentTag
					: undefined
			let tag = val.tag_override || undefined
			if (parentTag && flowStore?.val?.value?.preserve_step_tags) {
				tag ??=
					(await FlowService.getFlowByPath({ workspace: opWs!, path: val.path })).tag || parentTag
			} else if (parentTag) {
				tag = parentTag
			}
			await jobLoader?.runFlowByPath(val.path, args, callbacks, tag)
		} else if (val.type == 'aiagent') {
			const { schema } = await loadSchemaFromModule(mod, opWs)

			// A linked step whose agent has an unsaved draft is tested as the draft, the same way the
			// whole-flow preview and the agent editor's own test pane run it. `inlineAgentDraft`
			// clears `agent` and moves the draft's brain and tools onto the step, so the branches
			// below then treat it as a standalone agent.
			let draft: LinkedAgentDraft | undefined
			if (val.agent) {
				const linked = normalizeAgentRef(val.agent)
				try {
					draft = (await loadLinkedAgentDrafts([linked], opWs)).get(linked)
				} catch (err: any) {
					// The load refuses when the agent's unsaved changes cannot be read, and this function's
					// caller neither awaits nor catches: without this the rejection is unhandled and the
					// button appears to do nothing, with the test already marked as started.
					sendUserToast(`Could not run test: ${err?.body ?? err}`, true)
					// Guarded like every other access to it here: the entry is only created for steps the
					// panel is tracking, and this runs on a path where it may never have been.
					if (modulesTestStates.states[mod.id]) {
						modulesTestStates.states[mod.id].loading = false
					}
					return
				}
			}
			const agentVal = draft ? inlineAgentDraft(val, draft.args) : val

			// `args` spans the whole AI agent schema, so on a linked step it carries every brain key as
			// undefined; overlaying those would shadow the draft's brain, so an inlined step takes only
			// the inputs its form offers.
			// The test form only covers the schema it was given, and for a standalone agent that may be
			// the flow-local one (the agent editor shows the brain in its own form, not here). Take the
			// brain from the module as authored and let the form's own keys win over it, so an edit made
			// in the form after the test panel mounted is what runs. A linked agent needs none of this:
			// the server reads its brain from the resource.
			const inputTransforms = agentTestInputTransforms(
				agentVal.agent ? {} : ((agentVal.input_transforms ?? {}) as Record<string, InputTransform>),
				args,
				// An override the step does not hold is left out: fed from the form it would arrive as an
				// authored empty value, which clears the agent's saved effort.
				(draft ? AGENT_LINKED_STEP_KEYS : Object.keys(args)).filter(
					(key) =>
						!(AGENT_OVERRIDE_KEYS as readonly string[]).includes(key) ||
						val.input_transforms?.[key] != undefined
				)
			)

			await jobLoader?.runFlowPreview(
				args,
				{
					value: {
						modules: [
							{
								id: mod.id,
								// A linked step has no tools of its own: the resource's tools are resolved
								// server-side from `agent`. `tool_inputs` goes in either way — a step forked
								// for editing has no `agent` yet still carries the flow's bindings, which the
								// runtime overlays, so the preview must test against them too.
								value: {
									type: 'aiagent',
									...(agentVal.agent ? { agent: agentVal.agent } : { tools: agentVal.tools ?? [] }),
									tool_inputs: agentVal.tool_inputs,
									input_transforms: inputTransforms as AiAgent['input_transforms']
								} as Extract<FlowModule['value'], { type: 'aiagent' }>
							}
						]
					},
					summary: '',
					schema
				},
				callbacks,
				previewBase,
				onBehalfOf,
				true
			)
		} else if (val.type == 'aidecision') {
			const { schema } = await loadSchemaFromModule(mod, opWs)
			const inputTransforms = Object.fromEntries(
				Object.keys(args).map((key) => [key, { expr: `flow_input.${key}`, type: 'javascript' }])
			) as AiDecision['input_transforms']
			await jobLoader?.runFlowPreview(
				args,
				{
					value: {
						modules: [
							{
								id: mod.id,
								value: { type: 'aidecision', input_transforms: inputTransforms, tag: val.tag }
							}
						]
					},
					summary: '',
					schema
				},
				callbacks,
				previewBase,
				onBehalfOf,
				true
			)
		} else {
			throw Error('Not supported module type')
		}
	}

	function jobDone(testJob: Job & { result?: any }) {
		if (testJob && !testJob.canceled && testJob.type == 'CompletedJob') {
			if (flowStateStore.val[mod.id]) {
				flowStateStore.val[mod.id] = {
					...flowStateStore.val[mod.id],
					previewResult: testJob.result,
					previewSuccess: testJob.success,
					previewJobId: testJob.id,
					previewLogs: testJob['logs']
				}
			}
			stepHistoryLoader?.resetInitial(mod.id)
		}
		if (modulesTestStates.states[mod.id]) {
			modulesTestStates.states[mod.id].testJob = testJob
		}
		onJobDone?.()
	}

	export function cancelJob() {
		modulesTestStates.states[mod.id]?.cancel?.()
	}

	$effect(() => {
		// Update testIsLoading to read the state from parent components
		testIsLoading = modulesTestStates.states?.[mod.id]?.loading ?? false
	})

	$effect(() => {
		// Update testJob to read the state from parent components
		testJob = modulesTestStates.states?.[mod.id]?.testJob
	})

	modulesTestStates.states[untrack(() => mod).id] = {
		...(modulesTestStates.states?.[untrack(() => mod).id] ?? { loading: false }),
		loading: testIsLoading,
		testJob: testJob
	}
</script>

<JobLoader
	noCode={true}
	toastError={noEditor}
	workspaceOverride={opWs}
	bind:scriptProgress
	bind:this={jobLoader}
	bind:isLoading={
		() => modulesTestStates.states[mod.id]?.loading ?? false,
		(v) => {
			let newLoading = v ?? false
			if (modulesTestStates.states && modulesTestStates.states?.[mod.id]?.loading !== newLoading) {
				modulesTestStates.states[mod.id] = {
					...(modulesTestStates.states?.[mod.id] ?? {}),
					loading: newLoading,
					hiddenInGraph: false
				}
			}
		}
	}
	bind:job={
		() => modulesTestStates.states[mod.id]?.testJob,
		(v) => modulesTestStates.states[mod.id] && (modulesTestStates.states[mod.id].testJob = v)
	}
	loadPlaceholderJobOnStart={{
		type: 'QueuedJob',
		id: '',
		running: false,
		canceled: false,
		job_kind: 'preview',
		permissioned_as: '',
		is_flow_step: false,
		email: '',
		visible_to_owner: true,
		tag: ''
	}}
/>
