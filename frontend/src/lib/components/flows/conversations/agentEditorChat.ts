import type { AiAgent, FlowModule, InputTransform, OpenFlow } from '$lib/gen'
import { AGENT_FLOW_LOCAL_KEYS } from '../agentResourceUtils'
import { agentMemoryMode, keepsManagedMemory } from '../agentFormFields'
import { mcpInputExpr, mcpPassedInputs, withMcpInputs } from '../mcpPassedInputs'

/**
 * What an agent's chat runs, and files its conversations, under. Conversations are keyed by path
 * alone, and a flow may share the agent's, so the suffix is one no flow path can carry (its
 * segments are `[\w-]`): otherwise each would list the other's chats, and continuing one would run
 * a step that never saw its memory. The first two segments, which the server checks a preview
 * run's path against, stay the agent's.
 */
export function agentChatPath(agentPath: string): string {
	return `${agentPath}.chat`
}

/** The agent a conversation's path files it under, or undefined for a flow's own chat. */
export function agentOfChatPath(chatPath: string): string | undefined {
	return chatPath.endsWith('.chat') ? chatPath.slice(0, -'.chat'.length) : undefined
}

/** The id of the one step a saved agent's run is made of, as the server names it too: job-read
 *  scoping and the run's agent detection match on it, so it is only ever relabeled for display. */
export const AGENT_STEP_ID = '__wm_agent_root'

/**
 * Where a run's path links when the run is an agent's, which is a flow preview filed under no flow:
 * a test run (`.chat`) to the agent's editor, a run of the deployed agent to its page. Undefined
 * for any other run.
 */
export function agentRunHref(
	job: { job_kind?: string; script_path?: string; raw_flow?: { modules?: { id: string }[] } },
	workspace: string | undefined
): string | undefined {
	const path = job.script_path
	if (job.job_kind !== 'flowpreview' || !path) return undefined
	const query = workspace ? `?workspace=${workspace}` : ''
	if (path.endsWith('.chat')) return `/agents/edit/${path.slice(0, -'.chat'.length)}${query}`
	const modules = job.raw_flow?.modules
	if (modules?.length === 1 && modules[0].id === AGENT_STEP_ID) {
		return `/agents/get/${path}${query}`
	}
	return undefined
}

/** What a run shows for that step: the agent it ran, read off the run's path. */
export function agentStepLabel(runPath: string | undefined): string {
	return runPath?.replace(/\.chat$/, '') || 'AI Agent'
}

/**
 * The inputs of the flow a saved agent is chatted with: the message, and the files the composer's
 * paperclip uploads. `user_message` is the name the server requires of a chat-mode run.
 */
export const AGENT_CHAT_SCHEMA = {
	$schema: 'https://json-schema.org/draft/2020-12/schema',
	type: 'object',
	properties: {
		user_message: { type: 'string', description: 'Message from user' },
		user_attachments: {
			type: 'array',
			items: { type: 'object', resourceType: 's3object' },
			description: 'Images or PDFs for the agent to read'
		}
	},
	required: ['user_message']
}

/**
 * The chat-mode flow one turn of the agent editor's chat runs: the agent as edited, alone, reading
 * the message and files from the chat. Every other flow-local input is dropped, `memory_id` above
 * all: a step memory id, even an empty one, would replace the conversation's and the agent would
 * not remember the turns before.
 */
export function agentChatFlow(agent: FlowModule): OpenFlow {
	const value = agent.value as AiAgent
	const mcpInputs = mcpPassedInputs(value.tools)
	const brain = Object.fromEntries(
		Object.entries(value.input_transforms ?? {}).filter(
			([key]) => !(AGENT_FLOW_LOCAL_KEYS as readonly string[]).includes(key)
		)
	)
	return {
		summary: '',
		value: {
			chat_input_enabled: true,
			modules: [
				{
					id: agent.id,
					value: {
						...value,
						input_transforms: {
							...brain,
							user_message: { type: 'javascript', expr: 'flow_input.user_message' },
							user_attachments: { type: 'javascript', expr: 'flow_input.user_attachments' },
							...Object.fromEntries(
								mcpInputs.map((i) => [i, { type: 'javascript', expr: mcpInputExpr(i) }])
							)
						} as AiAgent['input_transforms']
					}
				}
			]
		},
		schema: withMcpInputs(AGENT_CHAT_SCHEMA, mcpInputs)
	}
}

/** What the agent as configured takes away from a chat. */
export type AgentChatGap = {
	/** No managed memory: every message would be answered without the ones before it, so the
	 *  chat is not offered at all. */
	memory: boolean
	/** Whether turning memory on is a plain switch, rather than replacing an older manual list. */
	memoryCanTurnOn: boolean
	/** Why a turn shows nothing until its run ends: streaming switched off, or an image answer,
	 *  which the worker never streams whatever the setting. */
	noStream: 'off' | 'image' | undefined
}

function staticValue(transform: InputTransform | undefined): unknown {
	return transform?.type === 'static' ? transform.value : undefined
}

export function agentChatGap(
	transforms: Record<string, InputTransform> | undefined
): AgentChatGap | undefined {
	const memory = staticValue(transforms?.['memory'])
	const gap: AgentChatGap = {
		memory: !keepsManagedMemory(memory),
		memoryCanTurnOn: agentMemoryMode(memory) === 'off',
		noStream:
			staticValue(transforms?.['output_type']) === 'image'
				? 'image'
				: // Unset streams: it is on by default.
					staticValue(transforms?.['streaming']) === false
					? 'off'
					: undefined
	}
	return gap.memory || gap.noStream ? gap : undefined
}
