import type { Schema, SchemaProperty } from '$lib/common'
import { saveInputField } from '$lib/components/schema/inputField'
import { push } from '$lib/history.svelte'
import { emptySchema } from '$lib/utils'
import type { FlowEditorContext } from '../types'

/** Adds flow input `name`, asked for with the field of the step input it is made for, as one undo
 *  step. A flow that already has an input of that name keeps it as it is. The flow's schema keeps
 *  `stepField`'s nested objects, so it must be a copy of the step's. */
export function addFlowInput(
	{
		flowStore,
		previewArgs,
		history
	}: Pick<FlowEditorContext, 'flowStore' | 'previewArgs' | 'history'>,
	name: string,
	stepField: SchemaProperty,
	required: boolean
) {
	const schema = (flowStore.val.schema ?? emptySchema()) as Schema
	if (Object.hasOwn(schema.properties ?? {}, name)) return
	// These belong to the step's form: the flow's form would evaluate a `showExpr` against the
	// flow's inputs instead of the step's, which could hide the field and drop its value.
	const {
		showExpr,
		hideWhenChatEnabled,
		lockOneOfWhenChatEnabled,
		default: value,
		...field
	} = stepField
	push(history, flowStore.val)
	const next = saveInputField(
		schema,
		previewArgs.val,
		undefined,
		name,
		// A parsed step input without a default carries `null`.
		value == null ? field : { ...field, default: value },
		required
	)
	flowStore.val.schema = next.schema
	previewArgs.val = next.args
}
