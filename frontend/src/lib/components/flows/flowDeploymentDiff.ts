import type { Flow, FlowValue } from '$lib/gen'
import { cleanValueProperties, orderedJsonStringify, type Value } from '$lib/utils'
import { computeFlowModuleDiff, findModuleInFlow, hasInputSchemaChanged } from './flowDiff'
import { collectFlowNodes } from './flowTree'
import { describeStepChange } from './stepReview'

// Bun emits both {} and {"dependencies": {}} for scripts with no dependencies.
// The <empty> marker alone says nothing about the package manifest.
const EMPTY_BUN_LOCK =
	/^\s*\{\s*(?:"dependencies"\s*:\s*\{\s*\}\s*)?\}\r?\n\/\/bun\.lockb?\r?\n<empty>\s*$/

/** Only on a comparison copy. The editable flow and the YAML diff keep the original lock. */
export function removeEmptyStepMetadata(flow: FlowValue) {
	for (const { module } of collectFlowNodes(flow)) {
		const step = module.value
		if ('assets' in step && step.assets?.length === 0) delete step.assets
		if (step.type !== 'rawscript' || step.lock == null) continue
		if (
			step.lock === '' ||
			((step.language === 'bun' || step.language === 'bunnative') && EMPTY_BUN_LOCK.test(step.lock))
		) {
			delete step.lock
		}
	}
}

type ComparedFlow = Partial<Flow> & { draft_triggers?: unknown[] }

function omitFalseDefaults(record: Record<string, unknown> | undefined, ...keys: string[]) {
	if (!record) return
	for (const key of keys) {
		if (record[key] === false) delete record[key]
	}
}

// The worker defaults skip_failures to true in a for-loop and false in a while-loop.
// A recursive false filter also erases input values, schema defaults and disabled triggers.
export function cleanFlowForComparison(flow: Value): Value {
	const cleaned = cleanValueProperties(flow)
	omitFalseDefaults(
		cleaned,
		'archived',
		'dedicated_worker',
		'visible_to_runner_only',
		'ws_error_handler_muted'
	)
	const value: FlowValue | undefined = cleaned.value
	if (!value) return cleaned
	omitFalseDefaults(
		value,
		'same_worker',
		'preserve_step_tags',
		'cache_ignore_s3_path',
		'chat_input_enabled'
	)
	let nodes
	try {
		nodes = collectFlowNodes(value)
	} catch {
		// An invalid graph must still open in the YAML diff.
		return cleaned
	}
	for (const { module } of nodes) {
		omitFalseDefaults(
			module,
			'continue_on_error',
			'apply_preprocessor',
			'pass_flow_input_directly',
			'cache_ignore_s3_path'
		)
		omitFalseDefaults(module.stop_after_if, 'error_include_result')
		omitFalseDefaults(module.stop_after_all_iters_if, 'error_include_result')
		const step = module.value
		if (!step) continue
		if (step.type === 'forloopflow') omitFalseDefaults(step, 'parallel', 'squash')
		if (step.type === 'whileloopflow') omitFalseDefaults(step, 'skip_failures', 'squash')
		if (step.type === 'branchone' || step.type === 'branchall') {
			for (const branch of step.branches) omitFalseDefaults(branch, 'skip_failure')
		}
	}
	return cleaned
}

function comparisonParts(flow: ComparedFlow) {
	// The draft base is shown separately. Step version pins belong to the steps.
	const cleaned: ComparedFlow = cleanFlowForComparison(flow)
	const { value, schema, version_id: _base, draft_triggers, ...settings } = cleaned
	if (!value) return
	removeEmptyStepMetadata(value)
	const { modules, failure_module, preprocessor_module, ...flowSettings } = value
	return {
		steps: { modules, failure_module, preprocessor_module },
		schema,
		settings: { ...settings, value: flowSettings },
		draft_triggers
	}
}

function stepChanges(before: FlowValue, after: FlowValue) {
	const { afterActions } = computeFlowModuleDiff(before, after)
	const ids = Object.keys(afterActions)
	if (!ids.length) return 'Step order changed'
	if (ids.length > 1) return 'Steps changed'
	const [id] = ids
	const from = findModuleInFlow(before, id)
	const to = findModuleInFlow(after, id)
	const detail = from && to && describeStepChange(from, to)
	return detail ? `Step ${id} · ${detail}` : `Step ${id} changed`
}

export function flowDeploymentChanges(deployed: ComparedFlow | undefined, draft: ComparedFlow) {
	const before = deployed && comparisonParts(deployed)
	if (!before) return ''
	const after = comparisonParts(draft)
	if (!after) return ''
	const changes: string[] = []
	if (orderedJsonStringify(before.steps) !== orderedJsonStringify(after.steps)) {
		changes.push(stepChanges(before.steps, after.steps))
	}
	if (hasInputSchemaChanged(before, after)) changes.push('Flow inputs changed')
	if (orderedJsonStringify(before.settings) !== orderedJsonStringify(after.settings)) {
		changes.push('Flow settings changed')
	}
	if (after.draft_triggers?.length) changes.push('Trigger changes')
	return changes.join(' · ')
}
