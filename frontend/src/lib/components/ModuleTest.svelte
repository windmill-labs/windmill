<script lang="ts">
	import { summarizeInputs } from './flows/testing/runLabel'
	import { stepRevision } from './graph/flowRunEditedSteps'
	import {
		FlowService,
		ScriptService,
		type AiAgent,
		type AiDecision,
		type FlowModule,
		type InputTransform,
		type Job
	} from '$lib/gen'
	import { getScriptByPath } from '$lib/scripts'
	import { getContext, onDestroy, untrack } from 'svelte'
	import type { FlowEditorContext } from './flows/types'
	import JobLoader, { type Callbacks } from './JobLoader.svelte'
	import { getStepHistoryLoaderContext } from './stepHistoryLoader.svelte'
	import { getEditorStoragePath } from './editorStoragePathContext'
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
	import { getFlowTestSession } from './flows/testing/flowTestSession.svelte'
	import { testUpToStep } from './flows/testing/TestFlowButton.svelte'
	import { stepName, throughStep } from './flows/testing/throughStep'
	import type { StepArgsProblem } from './flows/stepsInputArgs.svelte'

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
		selectionManager,
		stepsInputArgs,
		previewArgs,
		modulesTestStates,
		devTempScriptRefs,
		opWorkspace
	} = getContext<FlowEditorContext>('FlowEditorContext')

	const storagePath = getEditorStoragePath()
	let previewBase = $derived($pathStore || storagePath?.() || '')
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
	// Whether the test the step's `loading` stands for runs in this instance's loader.
	let loadingHere = false

	export async function runTestWithStepArgs(active?: () => boolean) {
		await quickjsReady()
		if (active && !active()) return
		const loopProblem = testSession?.prepareLoopInputs(mod, (name) =>
			stepsInputArgs.isArgManuallySet(mod.id, name)
		)
		const problem: StepArgsProblem | undefined = loopProblem
			? { message: loopProblem }
			: stepsInputArgs.updateStepArgs(mod.id, flowStateStore.val, flowStore?.val, previewArgs?.val)
		if (testSession && selectionManager.getSelectedId() === mod.id)
			testSession.tab = problem ? 'inputs' : 'result'
		if (problem) {
			showProblem(problem)
			return
		}
		await runTest(stepsInputArgs.getStepArgs(mod.id), active)
	}

	function showProblem({ message, input, waitsFor }: StepArgsProblem) {
		const flow = flowStore?.val?.value
		if (!waitsFor || !testSession || !flow || !throughStep(flow, mod.id)) {
			sendUserToast(message, true)
			return
		}
		const name = stepName(flow, waitsFor)
		const context = { session: testSession, flowStore, selectionManager }
		sendUserToast(
			`${name.charAt(0).toUpperCase()}${name.slice(1)} needs to run first: ${input} uses its result.`,
			'info',
			[{ label: 'Test up to this step', callback: () => testUpToStep(context, mod.id) }]
		)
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

	export async function runTest(args: any, active?: () => boolean) {
		const val = mod.value
		const history = testSession?.history
		const step = mod.id
		// Linked steps fetch code, schemas or routing before dispatch. A user who left
		// that step during the lookup must neither start it nor lose the previous result.
		function begin() {
			const state = modulesTestStates.states[step]
			if (!jobLoader || step !== mod.id || (active && (!active() || state?.loading))) return
			jobProgressReset?.()
			testSession?.closeRun()
			if (state) {
				if (testSession?.isTestedAlone(step)) testSession.discardStepTest(step)
				state.cancel = async () => {
					if (testSession) return jobLoader?.cancelAndWatch()
					const current = modulesTestStates.states[step]
					if (current) current.testJob = undefined
					await jobLoader?.cancelJob()
				}
				modulesTestStates.runTestCb?.(step)
			}
			return jobLoader
		}
		const revision = testSession && stepRevision({ modules: [mod] })
		const subflow = val.type === 'flow' ? val.path : undefined
		const timeout = staticTimeout(mod.timeout)
		const schema = $state.snapshot(flowStateStore.val[mod.id]?.schema)
		let callbacks: Callbacks = {
			started: ({ id }) => {
				history?.record(id, { step, subflow, revision })
				if (testSession && history === testSession.history) testSession.runsVersion++
			},
			done: (x) => {
				if (history !== testSession?.history || step !== mod.id) return
				if (testSession && x.id) {
					if (schema) testSession.inputSchemas.set(x.id, schema)
					const fields = Object.keys(schema?.properties ?? {}).filter(
						(key) => x.args?.[key] != null
					)
					const inputs = Object.fromEntries(fields.map((key) => [key, x.args?.[key]]))
					testSession.stepTests.set(x.id, {
						revision,
						inputs: fields.length ? summarizeInputs(inputs, schema) : undefined
					})
				}
				jobDone(x)
			}
		}
		if (val.type == 'rawscript') {
			await begin()?.runPreview(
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
			const script = val.hash
				? await ScriptService.getScriptByHash({ workspace: opWs!, hash: val.hash })
				: await getScriptByPath(val.path, opWs)
			await begin()?.runPreview(
				val.path,
				script.content,
				script.language,
				mod.id === 'preprocessor' ? { _ENTRYPOINT_OVERRIDE: 'preprocessor', ...args } : args,
				flowStore?.val?.tag ?? (val.tag_override ? val.tag_override : script.tag),
				script.lock,
				val.hash ?? script.hash,
				callbacks,
				previewBase,
				undefined,
				undefined,
				timeout,
				{
					onBehalfOf:
						previewOnBehalfOf(
							operatingUser.current,
							script.on_behalf_of,
							script.on_behalf_of_email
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
			await begin()?.runFlowByPath(val.path, args, callbacks, tag)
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
					if (active && !active()) return
					sendUserToast(`Could not run test: ${err?.body ?? err}`, true)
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

			await begin()?.runFlowPreview(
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
				onBehalfOf
			)
		} else if (val.type == 'aidecision') {
			const { schema } = await loadSchemaFromModule(mod, opWs)
			const inputTransforms = Object.fromEntries(
				Object.keys(args).map((key) => [key, { expr: `flow_input.${key}`, type: 'javascript' }])
			) as AiDecision['input_transforms']
			await begin()?.runFlowPreview(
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
				onBehalfOf
			)
		} else {
			throw Error('Not supported module type')
		}
	}

	const testSession = getFlowTestSession()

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
		// The list of runs holds the tests of steps alone too.
		if (testSession) testSession.runsVersion++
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

	// A step's test and its result outlive the component that ran it, so the state another
	// instance left is kept, its `testJob` included.
	const stepId = untrack(() => mod).id
	modulesTestStates.states[stepId] = {
		...(modulesTestStates.states[stepId] ?? { loading: false }),
		run: runTestWithStepArgs
	}

	onDestroy(() => {
		const state = modulesTestStates.states[stepId]
		if (!state) return
		if (state.run === runTestWithStepArgs) delete state.run
		// The job's watcher goes with this component: nothing else would end the test it started.
		if (loadingHere) {
			state.loading = false
			if (state.testJob?.type !== 'CompletedJob') state.testJob = undefined
		}
	})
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
			// An idle loader reports that it is not loading as soon as it mounts, which must not
			// end the test another instance runs for the same step.
			if (!newLoading && !loadingHere) return
			loadingHere = newLoading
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
