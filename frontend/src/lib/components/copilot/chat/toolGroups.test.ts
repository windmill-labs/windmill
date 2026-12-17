import { describe, expect, it } from 'vitest'
import type { DisplayMessage } from './shared'
import {
	createChatItemGrouper,
	groupHeader,
	groupToolRuns,
	type GroupingTools,
	type GroupState,
	type ToolGroup
} from './toolGroups'

// What the chat's tool definitions mark `lookup`, `testRun` and `draftWrite`, for the calls these
// cases make.
const TOOLS: GroupingTools = {
	lookups: new Set([
		'read_workspace_item',
		'list_workspace_items',
		'search_workspace',
		'search_docs',
		'list_runs',
		'list_workers',
		'read_flow_module_code',
		'inspect_inline_script',
		'get_lint_errors',
		'read_app_file',
		'search_app',
		'search_mcp_tools',
		'call_mcp_read_tool',
		'get_db_schema',
		'search_hub_scripts'
	]),
	testRuns: new Map([
		['test_run_script', 'script'],
		['test_run_flow', 'flow'],
		['test_run_app_runnable', 'app'],
		['test_run_agent', 'agent']
	]),
	draftWrites: new Map([
		['write_schedule', 'schedule'],
		['write_trigger', 'trigger'],
		['write_resource', 'resource'],
		['write_variable', 'variable']
	])
}

let nextId = 0
function tool(
	toolName: string,
	parameters: Record<string, unknown> = {},
	extra = {}
): DisplayMessage {
	return {
		role: 'tool',
		tool_call_id: `call_${nextId++}`,
		content: toolName,
		toolName,
		parameters,
		...extra
	}
}
function assistant(content: string, extra = {}): DisplayMessage {
	return { role: 'assistant', content, ...extra } as DisplayMessage
}

function shape(messages: DisplayMessage[]) {
	return groupToolRuns(messages, TOOLS).map((item) =>
		item.kind === 'group' ? { [item.groupKind]: item.entries.map((e) => e.index) } : item.index
	)
}

function header(messages: DisplayMessage[], state: GroupState = 'settled') {
	const group = groupToolRuns(messages, TOOLS).find((item) => item.kind === 'group') as ToolGroup
	const { prefix, label } = groupHeader(group, state)
	return prefix ? `${prefix} ${label}` : label
}

describe('groupToolRuns', () => {
	it('folds edits and reads of one flow, with thinking in between, into one group', () => {
		const flow = { path: 'f/a/flow' }
		expect(
			shape([
				assistant('Let me edit the flow.'),
				tool('read_flow_module_code', flow),
				tool('patch_flow_json', flow),
				assistant('', { reasoning: 'next step' }),
				tool('set_flow_module_code', flow),
				assistant('', { reasoning: 'done' }),
				assistant('All steps updated.')
			])
		).toEqual([0, { edit: [1, 2, 3, 4] }, 5, 6])
	})

	it('splits on a different flow, on visible text, and leaves a lone edit ungrouped', () => {
		const a = { path: 'f/a/flow' }
		const b = { path: 'f/b/flow' }
		expect(
			shape([
				tool('patch_flow_json', a),
				tool('patch_flow_json', a),
				tool('patch_flow_json', b),
				assistant('Now the other one.'),
				tool('patch_flow_json', b)
			])
		).toEqual([{ edit: [0, 1] }, 2, 3, 4])
	})

	it('never folds a call waiting for confirmation, and folds reads without an edit as exploring', () => {
		const flow = { path: 'f/a/flow' }
		expect(
			shape([
				tool('patch_flow_json', flow),
				tool('patch_flow_json', flow, { needsConfirmation: true, isLoading: true }),
				tool('read_flow_module_code', flow),
				tool('read_flow_module_code', flow)
			])
		).toEqual([0, 1, { explore: [2, 3] }])
		// Arguments of JSON `null` reach the row as they are.
		expect(shape([tool('search_docs', { query: 'a' }), tool('search_docs', null as any)])).toEqual([
			{ explore: [0, 1] }
		])
		expect(
			shape([
				tool('patch_flow_json', flow),
				tool('patch_flow_json', flow, {
					isLoading: true,
					outOfScope: { path: 'f/a/x', root: 'f/a', scope: 'f/b', verb: 'edit' }
				}),
				tool('patch_flow_json', flow)
			])
		).toEqual([0, 1, 2])
		expect(
			shape([
				tool('patch_flow_json', flow),
				tool('patch_flow_json', flow, { declinedByUser: true, error: 'Cancelled by user' }),
				tool('patch_flow_json', flow)
			])
		).toEqual([0, 1, 2])
		const sources = JSON.stringify({ sources: [{ url: 'https://example.com', title: 'x' }] })
		expect(
			shape([
				tool('search_docs'),
				tool('call_mcp_read_tool', { server: 'u/a/s', tool: 'search' }, { result: sources }),
				tool('patch_flow_json', flow, { heldForFolderInstructions: true }),
				tool('patch_flow_json', flow)
			])
		).toEqual([0, 1, 2, 3])
	})

	it('folds the calls queued behind another call into one waiting row', () => {
		const sql = (extra = {}) =>
			tool('exec_datatable_sql', { datatable_name: 'main', sql: 'select 1' }, extra)
		const queued = { isQueued: true, content: 'Execute SQL on "main"' }
		const batch = [
			sql({ needsConfirmation: true, isLoading: true }),
			sql(queued),
			tool('search_workspace', {}, { ...queued, content: 'Search workspace' })
		]
		expect(shape(batch)).toEqual([0, { waiting: [1, 2] }])
		expect(header(batch)).toBe('2 more calls waiting: Execute SQL on "main", Search workspace')
		// The call next in line shows as itself, before anything runs and between two calls.
		expect(shape([assistant(''), sql(queued), sql(queued)])).toEqual([0, 1, { waiting: [2] }])
		expect(shape([sql(), sql(queued), sql(queued)])).toEqual([0, 1, { waiting: [2] }])
		// Queued edits of one flow keep their edit group.
		const flow = { path: 'f/a/flow' }
		expect(
			shape([
				tool('search_workspace', {}, { isLoading: true }),
				tool('patch_flow_json', flow, queued),
				tool('patch_flow_json', flow, queued)
			])
		).toEqual([0, { edit: [1, 2] }])
		// A waiting row stops before queued calls that form their own group.
		expect(
			shape([
				sql({ needsConfirmation: true, isLoading: true }),
				sql(queued),
				tool('patch_flow_json', flow, queued),
				tool('patch_flow_json', flow, queued)
			])
		).toEqual([0, { waiting: [1] }, { edit: [2, 3] }])
	})

	it('keeps an edit whose arguments are still streaming in the group it follows', () => {
		const flow = { path: 'f/a/flow' }
		expect(
			shape([
				tool('patch_flow_json', flow),
				tool('patch_flow_json', '{"path":"f/a/flow","old_str' as never, {
					isStreamingArguments: true
				}),
				tool('set_flow_module_code', '{"pa' as never, { isStreamingArguments: true })
			])
		).toEqual([{ edit: [0, 1, 2] }])
		expect(
			shape([
				tool('patch_flow_json', flow),
				tool('patch_flow_json', '{"path":"f/b/flow","old_str' as never, {
					isStreamingArguments: true
				})
			])
		).toEqual([0, 1])
	})

	it('lets a call with no arguments yet join a group but not start one', () => {
		const queued = (toolName: string) =>
			tool(toolName, {}, { parameters: undefined, isQueued: true })
		expect(shape([queued('delete_app_file'), queued('delete_app_runnable')])).toEqual([
			0,
			{ waiting: [1] }
		])
		expect(shape([tool('patch_app_file', { path: 'f/a/x' }), queued('delete_app_file')])).toEqual([
			{ edit: [0, 1] }
		])
		// Arguments without a path are a call the tool will reject, not an edit of the open
		// flow; only flow-mode tools, which never take a path, share the open flow.
		expect(
			shape([tool('write_app_file', { file_path: '/a' }), tool('patch_app_file', {})])
		).toEqual([0, 1])
		expect(
			shape([
				tool('set_module_code', { moduleId: 'a' }),
				tool('patch_flow_json', { old_string: 'a', new_string: 'b' }),
				tool('set_module_code', { moduleId: 'b' })
			])
		).toEqual([{ edit: [0, 1, 2] }])
		// A global-only flow tool always takes a path, so without one its item is unknown.
		expect(shape([tool('write_flow', { summary: 'x' }), tool('set_flow_module_code', {})])).toEqual(
			[0, 1]
		)
	})

	it('folds edits and reads of one app, apart from a flow at the same path', () => {
		const app = { path: 'f/a/x', file_path: '/src/App.tsx' }
		expect(
			shape([
				tool('read_app_file', app),
				tool('patch_app_file', app),
				tool('write_app_runnable', { path: 'f/a/x', key: 'fetch' }),
				tool('patch_flow_json', { path: 'f/a/x' }),
				tool('patch_flow_json', { path: 'f/a/x' })
			])
		).toEqual([{ edit: [0, 1, 2] }, { edit: [3, 4] }])
	})

	it('folds app edits that carry a file diff, but not a script edit with one', () => {
		const app = { path: 'f/a/x' }
		const diff = { codeDiff: { before: 'a', after: 'b' } }
		expect(
			shape([
				tool('init_app', app),
				tool('write_app_file', { ...app, file_path: '/App.tsx' }, diff),
				tool('delete_app_runnable', { ...app, key: 'greet' }, diff),
				tool('write_script', { path: 'f/a/s' }, diff)
			])
		).toEqual([{ edit: [0, 1, 2] }, 3])
	})

	it('leaves a flow read that prepares an edit to the edit group, not the lookups before it', () => {
		const flow = { type: 'flow', path: 'f/a/flow' }
		expect(
			shape([
				tool('search_workspace'),
				tool('list_workspace_items'),
				tool('read_workspace_item', flow),
				tool('patch_flow_json', flow)
			])
		).toEqual([{ explore: [0, 1] }, { edit: [2, 3] }])
	})

	it('folds draft writes of any item kind, leaving out one awaiting approval and an agent', () => {
		const run = [
			tool('write_schedule', { path: 'f/a/daily' }),
			assistant('', { reasoning: 'next' }),
			tool('write_schedule', { path: 'f/a/hourly' }),
			tool('write_trigger', { kind: 'http', config: { path: 'f/a/hook' } }),
			tool('write_variable', { path: 'f/a/token' }, { error: 'invalid value' }),
			tool('write_resource', { path: 'f/a/pg', resource_type: 'postgresql' }),
			// Its `resource_type` has not streamed in yet: it may still turn out to be an agent.
			tool(
				'write_resource',
				{},
				{ parameters: '{"path":"f/a/bot","value":{"model"', isStreamingArguments: true }
			),
			tool('write_resource', { path: 'f/a/db' }, { needsConfirmation: true, isLoading: true }),
			tool('write_resource', { path: 'f/a/bot', resource_type: 'ai_agent' })
		]
		expect(shape(run)).toEqual([{ draft: [0, 1, 2, 3, 4, 5] }, 6, 7, 8])
		expect(header(run)).toBe('Drafted 2 schedules, 1 trigger, 1 resource')
	})

	it('folds consecutive lookups of any tool, split by a write or a row with its own card', () => {
		expect(
			shape([
				tool('search_workspace'),
				assistant('', { reasoning: 'look closer' }),
				tool('read_workspace_item', { type: 'script', path: 'f/a/s' }),
				tool('get_run', {}, { inspectedRun: { jobId: 'x' } }),
				tool('list_runs'),
				tool('search_docs'),
				tool('write_script', { path: 'f/a/s' }),
				tool('search_workspace')
			])
		).toEqual([{ explore: [0, 1, 2] }, 3, { explore: [4, 5] }, 6, 7])
	})

	it('folds test runs of one item and the edits between them, leaving a form awaiting input out', () => {
		const a = { path: 'f/a/script' }
		// A run form's row carries the run's arguments as `parameters`, and its path on the form.
		const run = (path = a.path, extra = {}) =>
			tool('test_run_script', { x: 1 }, { runForm: { path, args: { x: 1 } }, ...extra })
		const messages = [
			run(a.path, { error: 'boom' }),
			tool('edit_script', a, { codeDiff: { before: '1', after: '2' } }),
			run(),
			tool('edit_script', a),
			run('f/b/script'),
			run(),
			// Still preparing: its form has not opened yet.
			tool('test_run_script', a, { isLoading: true }),
			run(a.path, { isLoading: true })
		]
		expect(shape(messages)).toEqual([{ test: [0, 1, 2] }, 3, 4, 5, 6, 7])
		expect(header(messages)).toBe('Tested f/a/script · 2 runs · 1 change')
	})

	it("folds the global chat's lint of a script between its runs, and not a flow's lint at that path", () => {
		const a = { path: 'f/a/script' }
		const run = () => tool('test_run_script', { x: 1 }, { runForm: { path: a.path, args: {} } })
		const messages = [
			run(),
			tool('edit_script', a),
			tool('get_lint_errors', { type: 'script', ...a }),
			run(),
			tool('get_lint_errors', { type: 'flow', ...a, module_id: 'a' }),
			run()
		]
		expect(shape(messages)).toEqual([{ test: [0, 1, 2, 3] }, 4, 5])
	})

	it("folds the flow editor's test runs, whose `path` is the flow's own input, but not runs refused before starting", () => {
		const messages = [
			tool('test_run_flow', { path: '/tmp/a' }),
			tool('set_flow_json', {}),
			// A failed job still ran: its row carries the job's result.
			tool('test_run_flow', { path: '/tmp/b' }, { error: 'boom', result: { error: 'boom' } }),
			// Refused before any job: an error and no result, whatever path it was given.
			tool('test_run_flow', { path: 'f/missing/one' }, { error: 'Flow not found' }),
			tool('test_run_flow', { path: 'f/missing/two' }, { error: 'Flow not found' }),
			// An app runnable has no form either, and its path is the app's: still not a run.
			tool('test_run_app_runnable', { path: 'f/a/app' }, { error: 'No runnable "x"' }),
			tool('test_run_app_runnable', { path: 'f/a/app' }, { error: 'No runnable "x"' })
		]
		expect(shape(messages)).toEqual([{ test: [0, 1, 2] }, 3, 4, 5, 6])
		expect(header(messages)).toBe('Tested the flow · 2 runs · 1 change')
	})

	it("folds an agent's runs with the resource writes and reads between them", () => {
		const path = 'f/a/agent'
		const run = () => tool('test_run_agent', {}, { runForm: { path, args: {} } })
		const messages = [
			run(),
			tool('read_workspace_item', { path, type: 'resource' }, { readsAgent: true }),
			tool('write_resource', { path, resource_type: 'ai_agent', value: {} }),
			run(),
			// Another resource at the same path is not the agent.
			tool('write_resource', { path, resource_type: 'postgresql', value: {} }),
			run()
		]
		expect(shape(messages)).toEqual([{ test: [0, 1, 2, 3] }, 4, 5])
		expect(header(messages)).toBe('Tested f/a/agent · 2 runs · 1 change')
	})

	it('names what a group did', () => {
		const flow = { path: 'f/a/flow' }
		expect(
			header([
				tool('read_flow_module_code', flow),
				tool('patch_flow_json', flow),
				tool('patch_flow_json', flow)
			])
		).toBe('Edited f/a/flow · 2 changes')
		// A save rejected as a conflict reports it in `result`, not `error`: not a change.
		expect(
			header([
				tool('patch_flow_json', flow),
				tool('patch_flow_json', flow, { result: 'Conflict' }),
				tool('set_flow_module_code', flow, { result: 'Save failed' })
			])
		).toBe('Edited f/a/flow · 1 change')
		// Before any call runs, the header says what will happen, not what did.
		expect(
			header(
				[
					tool('patch_flow_json', flow, { isQueued: true }),
					tool('patch_flow_json', flow, { isQueued: true })
				],
				'queued'
			)
		).toBe('Edit f/a/flow · 2 changes')
		expect(
			header([
				tool('search_workspace'),
				tool('read_workspace_item'),
				tool('search_workspace'),
				tool('read_workspace_item'),
				tool('list_runs')
			])
		).toBe('Search workspace 2 times, read 2 workspace item, list runs')
		const mcp = (t: string) => tool('call_mcp_read_tool', { server: 'u/admin/github', tool: t })
		expect(header([mcp('list_issues'), mcp('get_issue'), mcp('get_issue')])).toBe(
			'github list issues, get issue 2 times'
		)
		expect(header([tool('search_mcp_tools'), mcp('list_issues'), mcp('get_issue')])).toBe(
			'github search mcp tools, list issues, get issue'
		)
		const other = tool('call_mcp_read_tool', { server: 'f/team/github', tool: 'get_issue' })
		expect(header([mcp('list_issues'), other])).toBe('List issues, get issue')
	})

	it('counts agent reads apart from other workspace item reads', () => {
		const read = { type: 'resource', path: 'f/a/x' }
		const agent = { readsAgent: true }
		expect(
			header([
				tool('read_workspace_item', read, agent),
				tool('read_workspace_item', read, agent),
				tool('read_workspace_item', read)
			])
		).toBe('Read 2 agents, read workspace item')
	})

	it('names the first three kinds of call and leaves the rest to `more`', () => {
		const group = groupToolRuns(
			[
				tool('search_workspace'),
				tool('list_runs'),
				tool('read_workspace_item'),
				tool('search_docs'),
				tool('search_workspace'),
				tool('list_workers')
			],
			TOOLS
		).find((item) => item.kind === 'group') as ToolGroup
		expect(groupHeader(group, 'settled')).toEqual({
			prefix: '',
			label: 'Search workspace 2 times, list runs, read workspace item',
			more: ['search docs', 'list workers']
		})
	})
})

describe('createChatItemGrouper', () => {
	it('keeps the history rows while only the live answer changes', () => {
		const group = createChatItemGrouper()
		const history = [
			assistant('done'),
			tool('read_workspace_item'),
			tool('list_runs'),
			assistant('more')
		]
		const first = group([...history, assistant('a', { streaming: true })], TOOLS)
		const second = group([...history, assistant('ab', { streaming: true })], TOOLS)
		expect(second).toHaveLength(first.length)
		second.slice(0, -1).forEach((item, i) => expect(item).toBe(first[i]))
		expect(second.at(-1)).toMatchObject({ kind: 'message', index: 4, message: { content: 'ab' } })
		expect(shape([...history, assistant('ab', { streaming: true })])).toEqual(
			second.map((item) =>
				item.kind === 'group' ? { [item.groupKind]: item.entries.map((e) => e.index) } : item.index
			)
		)
	})

	it('keeps every row but the one a tool status change replaced', () => {
		const group = createChatItemGrouper()
		const history = [assistant('done'), tool('run_script'), assistant('more')]
		const first = group(history, TOOLS)
		const updated = [history[0], { ...history[1], isLoading: false }, history[2]]
		const second = group(updated, TOOLS)
		expect(second[0]).toBe(first[0])
		expect(second[1]).not.toBe(first[1])
		expect(second[1]).toMatchObject({ message: updated[1] })
		expect(second[2]).toBe(first[2])
	})
})
