import type { Schema } from '$lib/common'
import type { PathRunType, RunnableByPath, StaticAppInput } from '$lib/components/apps/inputType'
import { schemaToInputsSpec } from '$lib/components/apps/utils'
import { defaultIfEmptyString } from '$lib/utils'

export type LoadedRunnableSchema = {
	schema: Schema
	summary: string | undefined
}

export function buildPathRunnableSelection(
	path: string,
	runType: PathRunType,
	loadedSchema: LoadedRunnableSchema,
	defaultUserInput: boolean,
	rawApps: boolean
): {
	runnable: RunnableByPath
	fields: Record<string, StaticAppInput>
} {
	return {
		runnable: {
			type: 'path',
			path,
			runType,
			schema: loadedSchema.schema,
			name: defaultIfEmptyString(loadedSchema.summary, path)
		},
		fields: schemaToInputsSpec(loadedSchema.schema, defaultUserInput || rawApps)
	}
}
