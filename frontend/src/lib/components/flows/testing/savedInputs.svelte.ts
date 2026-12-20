import { Save } from 'lucide-svelte'
import { InputService } from '$lib/gen'
import { sendUserToast } from '$lib/toast'
import type { Item } from '$lib/utils'
import type { InputSchema } from '$lib/components/runs/inputFields'
import type { FlowEditorContext } from '../types'
import type { FlowTestSession } from './flowTestSession.svelte'
import { savedInputName } from './runLabel'

type InputsForm = Pick<FlowEditorContext, 'flowStore' | 'previewArgs'> & {
	session: FlowTestSession | undefined
	workspace: string | undefined
	/** Where saved inputs are kept: the deployed flow's path. */
	path: string | undefined
}

/** The flow's saved inputs as items of an Inputs menu, each filling the form, then one that saves
 * the form's values. None for a flow never deployed, which has nowhere to keep them. */
export async function savedInputItems(form: InputsForm): Promise<Item[]> {
	const { workspace, path } = form
	if (!workspace || !path) return []
	const saved = await InputService.listInputs({
		workspace,
		runnableId: path,
		runnableType: 'FlowPath',
		perPage: 8
	}).catch(() => [])
	return [
		...saved.map((input, i) => ({
			displayName: input.name,
			sectionTitle: i === 0 ? 'Saved inputs' : undefined,
			separatorTop: i === 0,
			action: () => fillSaved(form, workspace, input.id)
		})),
		{
			displayName: 'Save current inputs',
			icon: Save,
			separatorTop: saved.length === 0,
			action: () =>
				saveFlowInputs(
					workspace,
					path,
					$state.snapshot(form.previewArgs.val),
					form.flowStore.val.schema
				)
		}
	]
}

async function fillSaved(
	{ flowStore, previewArgs, session }: InputsForm,
	workspace: string,
	id: string
) {
	let args: Record<string, any>
	try {
		args = ((await InputService.getArgsFromHistoryOrSavedInput({
			jobOrInputId: id,
			workspace,
			allowLarge: true
		})) ?? {}) as Record<string, any>
	} catch (e) {
		sendUserToast(`Could not load the saved inputs: ${e}`, true)
		return
	}
	// As Fill inputs does: matching values replace the form's, the others stay.
	const fields = Object.keys(flowStore.val.schema?.properties ?? {})
	const values = Object.entries(args).filter(([key]) => fields.includes(key))
	previewArgs.val = { ...previewArgs.val, ...Object.fromEntries(values) }
	if (session) {
		session.inputSource = undefined
		session.inputRevision++
	}
}

/** Saves inputs under the flow's path, named after what they hold. */
export async function saveFlowInputs(
	workspace: string,
	path: string,
	args: Record<string, any>,
	schema: InputSchema | undefined
): Promise<void> {
	const name = savedInputName(args, schema)
	try {
		await InputService.createInput({
			workspace,
			runnableId: path,
			runnableType: 'FlowPath',
			requestBody: { name, args }
		})
		sendUserToast(`Saved the inputs as “${name}”`)
	} catch (e) {
		sendUserToast(`Could not save the inputs: ${e}`, true)
	}
}
