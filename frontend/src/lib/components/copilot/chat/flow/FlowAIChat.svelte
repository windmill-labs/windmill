<script lang="ts">
	import FlowModuleSchemaMap from '$lib/components/flows/map/FlowModuleSchemaMap.svelte'
	import { getContext, tick } from 'svelte'
	import { deepEqual } from 'fast-equals'
	import type { ExtendedOpenFlow, FlowEditorContext } from '$lib/components/flows/types'
	import { ApiError, type InputTransform } from '$lib/gen'
	import type { FlowAIChatHelpers } from './core'
	import { chatMemoryId } from '../global/core'
	import { createInlineScriptSession } from './inlineScriptsUtils'
	import { loadSchemaFromModule } from '$lib/components/flows/flowInfers'
	import { getAiChatManager } from '../aiChatManagerContext'

	const aiChatManager = getAiChatManager()
	import { refreshStateStore } from '$lib/svelte5Utils.svelte'
	import type { FlowCopilotContext } from '../../flow'
	import type { ScriptLintResult } from '../shared'
	import {
		applyFlowJsonUpdate,
		isFlowSchemaChange,
		updateRawScriptModuleContent
	} from './helperUtils'
	import { findModuleInFlow } from '$lib/components/flows/flowTree'
	import { FLOW_OVERVIEW_ID } from '$lib/components/graph/selectionUtils.svelte'
	import { getEditorStoragePath } from '$lib/components/editorStoragePathContext'
	import { sendUserToast } from '$lib/toast'

	const editorStoragePath = getEditorStoragePath()

	let {
		flowModuleSchemaMap,
		onTestFlow
	}: {
		flowModuleSchemaMap: FlowModuleSchemaMap | undefined
		onTestFlow?: (conversationId?: string) => Promise<string | undefined>
	} = $props()

	const {
		flowStore,
		flowStateStore,
		selectionManager,
		currentEditor,
		previewArgs,
		opWorkspace,
		customUi
	} = getContext<FlowEditorContext>('FlowEditorContext')
	const selectedId = $derived(selectionManager.getSelectedId())

	const { exprsToSet } = getContext<FlowCopilotContext | undefined>('FlowCopilotContext') ?? {}
	const inlineScriptSession = createInlineScriptSession()

	// Get diffManager from the graph
	const diffManager = $derived(flowModuleSchemaMap?.getDiffManager())
	async function acceptPendingFlowEditsIfEnabled() {
		if (!aiChatManager.autoAcceptEditsActive || !diffManager) {
			return
		}

		await tick()
		if (diffManager.hasPendingChanges) {
			diffManager.acceptAll(flowStore)
			await tick()
		}
	}

	const flowHelpers: FlowAIChatHelpers = {
		// flow context
		getFlowAndSelectedId: () => {
			const flow = $state.snapshot(flowStore).val
			return {
				flow,
				selectedId:
					selectedId === 'settings-metadata' || selectedId === FLOW_OVERVIEW_ID ? '' : selectedId
			}
		},
		getRootModules: () => {
			return flowStore.val.value.modules
		},
		inlineScriptSession,
		setSnapshot: (snapshot: ExtendedOpenFlow) => {
			// A follow-up prompt has its own restore point, but must not accept pending edits.
			if (!diffManager?.hasPendingChanges) diffManager?.setBeforeFlow($state.snapshot(snapshot))
		},
		revertToSnapshot: (snapshot?: ExtendedOpenFlow) => {
			if (!diffManager) return

			const targetSnapshot = snapshot ?? diffManager.beforeFlow
			diffManager.revertToSnapshot(flowStore, snapshot)
			if ($currentEditor && targetSnapshot) {
				const module = findModuleInFlow(targetSnapshot.value, $currentEditor.stepId) ?? undefined
				if (module) {
					if ($currentEditor.type === 'script' && module.value.type === 'rawscript') {
						$currentEditor.editor.setCode(module.value.content)
					} else if ($currentEditor.type === 'iterator' && module.value.type === 'forloopflow') {
						$currentEditor.editor.setCode(
							module.value.iterator.type === 'javascript' ? module.value.iterator.expr : ''
						)
					}
				}
			}
		},

		// ai chat tools
		setCode: async (id: string, code: string) => {
			const target = findModuleInFlow(flowStore.val.value, id)
			if (target?.value.type !== 'rawscript') {
				throw new Error('Module not found or is not a rawscript')
			}

			// A partial write can match the original script and clear a pending review while
			// inference runs. Publish the code and its inferred inputs in one synchronous edit.
			const { input_transforms, schema } = await loadSchemaFromModule(
				{ ...target, value: { ...target.value, content: code } },
				opWorkspace?.()
			)
			const finish = diffManager?.beginAiEdit(flowStore)
			const module = updateRawScriptModuleContent(flowStore.val, id, code)
			if (!module) throw new Error('Script step no longer exists')
			inlineScriptSession.set(id, code)
			module.value.input_transforms = input_transforms
			refreshStateStore(flowStore)
			finish?.()

			// Update exprsToSet if this module is currently selected
			if (id === selectedId && exprsToSet) {
				exprsToSet.set(input_transforms)
			}

			if (flowStateStore.val[id]) {
				flowStateStore.val[id].schema = schema
			} else {
				flowStateStore.val[id] = {
					schema
				}
			}

			if ($currentEditor && $currentEditor.type === 'script' && $currentEditor.stepId === id) {
				$currentEditor.editor.setCode(code)
			}
			await acceptPendingFlowEditsIfEnabled()
		},
		canEditFlowInputs: () => customUi?.aiFlowInputs != false,
		getFlowInputsSchema: async () => {
			const s = flowStore.val.schema ?? {}
			return { type: 'object', properties: {}, required: [], ...s }
		},

		updateExprsToSet: (id: string, inputTransforms: Record<string, InputTransform>) => {
			if (id === selectedId && exprsToSet) {
				exprsToSet.set(inputTransforms)
			}
		},

		// accept/reject operations (via flowDiffManager)
		acceptAllModuleActions: () => {
			diffManager?.acceptAll(flowStore)
		},
		rejectAllModuleActions: () => {
			if (diffManager?.rejectAll(flowStore)) {
				sendUserToast('Steps you edited are still open for review.')
			}
		},
		hasPendingChanges: () => {
			return diffManager?.hasPendingChanges ?? false
		},

		selectStep: (id) => {
			// The step's editor must actually be on screen for the user to see what the
			// assistant is working on.
			selectionManager.selectId(id, { openPanel: true })
		},

		getStoragePath: () => editorStoragePath?.(),

		testFlow: async (args, conversationId) => {
			// Set preview args if provided
			if (args) {
				previewArgs.val = args
			}
			// Call the UI test function which opens preview panel
			try {
				return await onTestFlow?.(conversationId ?? chatMemoryId(flowStore.val.value))
			} catch (e) {
				// The flow chat is still answering in that conversation, and the server takes one
				// turn at a time. Said plainly here: the raw refusal names a job the model has
				// no use for.
				if (e instanceof ApiError && e.status === 409) {
					throw new Error(
						'That chat is still answering an earlier message; wait for it to finish before testing again.'
					)
				}
				throw e
			}
		},

		getLintErrors: async (moduleId: string): Promise<ScriptLintResult> => {
			const module = findModuleInFlow(flowStore.val.value, moduleId) ?? undefined
			if (!module || module.value.type !== 'rawscript') {
				return { errorCount: 0, warningCount: 0, errors: [], warnings: [] }
			}

			// Lint is read off the mounted editor, so the panel has to be open — with it
			// closed the poll below would time out and report a clean script.
			selectionManager.selectId(moduleId, { openPanel: true })

			// Poll until editor exists
			const maxWait = 3000
			const pollInterval = 100
			let elapsed = 0

			while (elapsed < maxWait) {
				if ($currentEditor?.type === 'script') {
					// Wait 500ms for LSP to analyze the code
					await new Promise((resolve) => setTimeout(resolve, 500))
					return $currentEditor.editor.getLintErrors()
				}

				await new Promise((resolve) => setTimeout(resolve, pollInterval))
				elapsed += pollInterval
			}

			return { errorCount: 0, warningCount: 0, errors: [], warnings: [] }
		},

		setFlowJson: async ({
			modules,
			schema,
			preprocessorModule,
			failureModule,
			groups,
			notes,
			settings
		}) => {
			if (!flowHelpers.canEditFlowInputs() && isFlowSchemaChange(flowStore.val.schema, schema)) {
				throw new Error(
					'The flow inputs (schema) are locked in this editor and cannot be added, changed or removed. Keep the schema exactly as it is: give steps static values or reference only the existing flow_input fields.'
				)
			}
			try {
				const finish = diffManager?.beginAiEdit(flowStore)
				const result = applyFlowJsonUpdate(flowStore.val, inlineScriptSession, {
					modules,
					schema,
					preprocessorModule,
					failureModule,
					groups,
					notes,
					settings
				})

				refreshStateStore(flowStore)
				finish?.()
				await acceptPendingFlowEditsIfEnabled()
				return result
			} catch (error) {
				throw new Error(
					`Failed to parse or apply JSON: ${error instanceof Error ? error.message : String(error)}`
				)
			}
		}
	}

	$effect(() => {
		if (
			!aiChatManager.autoAcceptEditsActive &&
			$currentEditor?.type === 'script' &&
			selectedId &&
			$currentEditor.stepId === selectedId &&
			diffManager?.moduleActions[selectedId]?.pending
		) {
			const editor = $currentEditor
			const handler = editor.editor.getAiChatEditorHandler()
			const id = selectedId
			const moduleLastSnapshot = diffManager.beforeFlow
				? (findModuleInFlow(diffManager.beforeFlow.value, selectedId) ?? undefined)
				: undefined
			const content =
				moduleLastSnapshot?.value.type === 'rawscript' ? moduleLastSnapshot.value.content : ''
			const current = findModuleInFlow(flowStore.val.value, id)
			if (
				handler &&
				content.length > 0 &&
				current?.value.type === 'rawscript' &&
				current.value.content !== content
			) {
				const proposedCode = current.value.content
				let cancelled = false
				void tick().then(() => {
					if (cancelled || editor.editor.getCode() !== proposedCode) return
					editor.editor.reviewAppliedCode(content, {
						onFinishedReview: () => {
							if (cancelled || $currentEditor !== editor || selectedId !== id) return
							// Monaco only shows the code. Inputs and settings still need a step review.
							if (
								editor.editor.getCode() === proposedCode &&
								!diffManager?.isManuallyEdited(id) &&
								deepEqual(moduleLastSnapshot, { ...current, value: { ...current.value, content } })
							) {
								diffManager?.acceptModule(id, flowStore)
							}
							editor.hideDiffMode()
						}
					})
				})
				return () => {
					cancelled = true
					// Resolving a step from the graph or header must also retire Monaco's revert actions.
					if (handler.getReviewMode() === 'revert')
						void handler.finish({ disableReviewCallback: true })
				}
			}
		}
	})

	$effect(() => {
		const cleanup = aiChatManager.setFlowHelpers(flowHelpers)
		return () => {
			cleanup()
		}
	})

	$effect(() => {
		const cleanup = aiChatManager.listenForSelectedIdChanges(
			selectedId,
			flowStore.val,
			flowStateStore.val,
			$currentEditor
		)
		return () => {
			cleanup()
		}
	})

	$effect(() => {
		const cleanup = aiChatManager.listenForCurrentEditorChanges($currentEditor)
		return () => {
			cleanup()
		}
	})
</script>
