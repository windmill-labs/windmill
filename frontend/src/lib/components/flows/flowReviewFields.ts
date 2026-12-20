import type { FlowValue } from '$lib/gen'
import { deepEqual } from 'fast-equals'
import { capitalize } from '$lib/utils/capitalize'
import { FLOW_VALUE_SETTINGS_KEYS } from '../copilot/chat/flow/flowValueSettings'

// Step IDs cannot contain a dash. These rows have review controls but no graph node.
const ORDER_ID = 'flow-order'
const keys = [...FLOW_VALUE_SETTINGS_KEYS, 'notes', 'groups'] as const
const fields = new Map<string, (typeof keys)[number]>(keys.map((key) => ['flow-' + key, key]))

const labels: Partial<Record<(typeof keys)[number], string>> = {
	groups: 'Step groups',
	notes: 'Notes',
	flow_env: 'Flow variables',
	chat_input_enabled: 'Chat mode',
	skip_expr: 'Stop flow if',
	cache_ttl: 'Cache duration',
	same_worker: 'Shared directory'
}

export function reviewFieldLabel(id: string) {
	if (id === ORDER_ID) return 'Step order'
	const key = fields.get(id)
	if (key) return labels[key] ?? capitalize(key.replaceAll('_', ' '))
}

export function flowFieldChanges(before: FlowValue, after: FlowValue) {
	const changes: Record<
		string,
		{
			description: string
			original: Record<string, unknown>
			current: Record<string, unknown>
		}
	> = {}
	for (const [id, key] of fields) {
		const from = before[key]
		const to = after[key]
		if (deepEqual(from, to)) continue
		const seconds =
			key === 'timeout' || key === 'cache_ttl' || key.endsWith('_s') || key.endsWith('_secs')
		const value = (v: unknown) => {
			if (typeof v === 'number') return seconds ? `${v}s` : String(v)
			if (typeof v === 'boolean') return v ? 'On' : 'Off'
			if (v == null) return 'Not set'
		}
		changes[id] = {
			description:
				value(from) && value(to)
					? `${value(from)} → ${value(to)}`
					: to == null
						? 'Removed'
						: from == null
							? 'Added'
							: 'Changed',
			original: { [key]: from },
			current: { [key]: to }
		}
	}
	// Insertions and removals have their own decisions. Only compare the order of surviving steps.
	const left = new Set(before.modules.map((m) => m.id))
	const right = new Set(after.modules.map((m) => m.id))
	const original = [...left].filter((id) => right.has(id))
	const current = [...right].filter((id) => left.has(id))
	if (!deepEqual(original, current)) {
		const labels = new Map(after.modules.map((m) => [m.id, m.summary || m.id]))
		const first = current.findIndex((id, i) => original[i] !== id)
		changes[ORDER_ID] = {
			description: `${labels.get(current[first])} now runs before ${labels.get(original[first])}`,
			original: { steps: original },
			current: { steps: current }
		}
	}
	return changes
}

export function applyFlowField(id: string, source: FlowValue, target: FlowValue) {
	const key = fields.get(id)
	if (key) {
		if (source[key] === undefined) delete target[key]
		else Object.assign(target, { [key]: source[key] })
	} else if (id === ORDER_ID) {
		const existing = new Map(target.modules.map((m) => [m.id, m]))
		const ordered = source.modules.flatMap((m) => existing.get(m.id) ?? [])
		const shared = new Set(ordered.map((m) => m.id))
		let index = 0
		target.modules = target.modules.map((m) => (shared.has(m.id) ? ordered[index++] : m))
	}
}
