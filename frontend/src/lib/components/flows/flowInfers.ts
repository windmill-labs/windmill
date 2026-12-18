import { inferArgs, loadSchemaFromPath } from '$lib/infer'
import { loadSchemaFlow } from '$lib/scripts'
import type { Schema } from '$lib/common'
import { emptySchema } from '$lib/utils'
import type { FlowModule, InputTransform } from '$lib/gen'
import { AGENT_LINKED_STEP_KEYS } from './agentResourceUtils'
import { ownScriptDraft } from './linkedDrafts.svelte'
import { get } from 'svelte/store'
import { workspaceStore } from '$lib/stores'
import { AGENT_UNSEEDED_KEYS } from './agentFormFields'
import { mcpPassedInputs, withMcpInputs } from './mcpPassedInputs'

function isSchema(s: unknown): s is Schema {
	return !!s && typeof s === 'object' && 'properties' in s
}

/** Display names for the memory field's options, so anything else naming the setting an author
 *  picked cannot drift from the button they see. */
export const MEMORY_OPTION_LABELS: Record<string, string> = {
	off: 'Off',
	compaction: 'On',
	window: 'Legacy',
	auto: 'Legacy (older)',
	manual: 'Previous messages (legacy)'
}

export function memoryOptionLabel(memory: any): string | undefined {
	// Managed memory that keeps no messages runs as off, and a note about what that state reads
	// must say so.
	if ((memory?.kind === 'window' || memory?.kind === 'auto') && !memory.context_length) {
		return MEMORY_OPTION_LABELS.off
	}
	return memory?.kind ? MEMORY_OPTION_LABELS[memory.kind] : undefined
}

export const AI_AGENT_SCHEMA: Schema = {
	$schema: 'https://json-schema.org/draft/2020-12/schema',
	properties: {
		provider: {
			type: 'object',
			format: 'ai-provider'
		},
		output_type: {
			type: 'string',
			description:
				'Whether the answer is text or an image. An image needs S3 storage on the workspace, and ignores tools.',
			enum: ['text', 'image'],
			default: 'text'
		},
		user_message: {
			type: 'string',
			description: 'The message sent to the agent as the user turn.'
		},
		system_prompt: {
			type: 'string',
			description: 'Sets how the agent behaves. Sent ahead of everything else.',
			// The one field people write paragraphs into, so it opens as a text area.
			minRows: 5,
			placeholder:
				"You are a support agent.\nLook up an answer with your tools before replying.\nCite what you used, and say you don't know rather than guessing."
		},
		streaming: {
			type: 'boolean',
			description: 'Stream the answer as it is produced.',
			default: true,
			showExpr: "fields.output_type !== 'image'"
		},
		memory: {
			type: 'object',
			description:
				'Windmill stores the conversation and sends it with each request. On keeps all of it, summarizing the older part as it nears the context window. Legacy keeps only the last messages.',
			enumLabels: MEMORY_OPTION_LABELS,
			// Chat mode keys memory on the conversation, so a chat whose agent has memory off
			// forgets every turn. Enabling chat mode turns it on; this keeps it there. A step
			// sitting at `off` stays switchable, or a flow that reached that state before —
			// an agent added to an already-chat-enabled flow — would have no way out of it.
			lockOneOfWhenChatEnabled:
				"Chat mode keys this agent's history on the conversation, so memory stays on while it is enabled.",
			oneOfHints: {
				off: 'Nothing is stored between runs.',
				compaction:
					'Keeps the whole conversation, summarizing older messages as it nears the context window.',
				window: 'Keeps only the most recent messages and drops older ones. Prefer On.',
				auto: 'Keeps only the most recent messages and drops older ones. Prefer On.'
			},
			oneOf: [
				{
					type: 'object',
					title: 'off',
					properties: {
						kind: { type: 'string', enum: ['off'] }
					}
				},
				{
					type: 'object',
					title: 'compaction',
					properties: {
						kind: { type: 'string', enum: ['compaction'] },
						context_window: {
							type: 'number',
							title: 'Context window',
							description:
								"Leave empty to use the model's context window. Unknown models use 128k tokens, so set it for custom models."
						}
					},
					required: ['kind']
				}
			],
			showExpr: "fields.output_type !== 'image'"
		},
		memory_id: {
			type: 'string',
			description:
				'Names the memory this step reads and writes, overriding the memory id the run was started with. Read only while managed memory is on, and not at all by an older auto or manual memory.',
			showExpr: "fields.output_type !== 'image'"
		},
		previous_messages: {
			type: 'array',
			description:
				'History the flow supplies, sent before the user message. Read only while managed memory is off, and not at all by an older auto or manual memory.',
			items: {
				type: 'object',
				properties: {
					role: {
						type: 'string',
						enum: ['user', 'assistant', 'system']
					},
					content: {
						type: 'string'
					},
					tool_calls: {
						type: 'array',
						nullable: true,
						items: {
							type: 'object',
							properties: {
								id: { type: 'string' },
								type: { type: 'string' },
								function: {
									type: 'object',
									properties: {
										name: { type: 'string' },
										arguments: { type: 'string' }
									}
								}
							}
						}
					},
					tool_call_id: {
						type: 'string',
						nullable: true,
						description: 'The ID of the tool call this message is responding to'
					}
				},
				required: ['role']
			},
			showExpr: "fields.output_type !== 'image'"
		},
		output_schema: {
			type: 'object',
			description: 'A JSON schema the answer has to follow.',
			format: 'json-schema',
			showExpr: "fields.output_type !== 'image'"
		},
		user_attachments: {
			type: 'array',
			description: 'Images or PDFs sent with the message. Needs S3 storage on the workspace.',
			items: {
				type: 'object',
				resourceType: 's3object'
			}
		},
		// The step's own roster fills `items.enum` in, so the static editor offers the tools this
		// agent actually has (`AiAgentStepInputs`). Absence, not an empty list, is what carries every
		// tool: a step that holds the field and names nothing has chosen to advertise none.
		// Shown for image output as the roster it narrows is, even though neither is used there.
		enabled_tools: {
			type: 'array',
			// Deliberately short. It is the only place the field's text is always on screen rather than
			// behind the row's tooltip, and the surface it shows on is the run form, which offers the
			// names in a picker and has no unset state to explain.
			description: 'Which of the agent tools a run may call.',
			items: {
				type: 'string'
			}
		},
		max_completion_tokens: {
			type: 'number',
			description: 'The most tokens the answer may use.'
		},
		temperature: {
			type: 'number',
			description: 'How random the generation is, from 0 for deterministic up to 2.'
		},
		max_iterations: {
			type: 'number',
			description: 'How many times the agent may loop over calling the model and running tools.',
			default: 10
		}
	},
	// `output_type` defaults to text on the backend, so leaving it unset is valid: the form drops
	// the row rather than showing a field whose value a run would ignore.
	required: ['provider'],
	type: 'object',
	order: [
		'provider',
		'output_type',
		'user_message',
		'system_prompt',
		'streaming',
		'memory',
		'memory_id',
		'previous_messages',
		'output_schema',
		'user_attachments',
		'enabled_tools',
		'max_completion_tokens',
		'temperature',
		'max_iterations'
	]
}

/** The inputs of an AI decision step: one call to a decision model (TypeSafe's Jev, Cloudflare's
 *  Clef, or OpenAI's or Gemini's Decisions API). */
export const AI_DECISION_SCHEMA: Schema = {
	$schema: 'https://json-schema.org/draft/2020-12/schema',
	properties: {
		provider: {
			type: 'object',
			format: 'ai-decision-provider',
			description:
				'The decision model to ask: TypeSafe (Jev), Cloudflare (Clef), OpenAI or Google AI (Decisions API).'
		},
		// Untyped, so the static editor takes any JSON: TypeSafe reads a string, an object or an
		// array of strings.
		state: {
			type: undefined,
			description:
				'The content to evaluate: a text, or an object with named parts. Extra detail makes the answers less accurate.',
			placeholder: 'e.g. "My order is late" or { "message": "..." }'
		},
		questions: {
			type: 'object',
			format: 'ai-decision-questions',
			description: 'What to ask about the state'
		}
	},
	required: ['provider', 'state', 'questions'],
	type: 'object',
	order: ['provider', 'state', 'questions']
}

/** Memory shapes the editor no longer offers for new steps. The step form offers one only to a step that still holds it,
 *  since the one-of field rewrites a value that matches none of its options. No field carries a
 *  default: the form writes one into a missing field on open, and a missing count runs as off. */
export const LEGACY_MEMORY_VARIANTS: Record<string, any> = {
	window: {
		type: 'object',
		title: 'window',
		properties: {
			kind: { type: 'string', enum: ['window'] },
			context_length: {
				type: 'number',
				title: 'Messages to keep',
				description: 'Number of most recent messages to load and store. 0 turns memory off.'
			}
		},
		required: ['kind', 'context_length']
	},
	auto: {
		type: 'object',
		title: 'auto',
		properties: {
			kind: { type: 'string', enum: ['auto'] },
			context_length: { type: 'number', title: 'Messages to keep' },
			memory_id: { type: 'string', title: 'Fixed memory id' }
		},
		required: ['kind']
	},
	manual: {
		type: 'object',
		title: 'manual',
		properties: {
			kind: { type: 'string', enum: ['manual'] },
			messages: { type: 'array', items: AI_AGENT_SCHEMA.properties?.previous_messages?.items }
		},
		required: ['kind', 'messages']
	}
}

/** The memory property to render for a value: a legacy kind is added as an option only while the
 *  value holds it. Otherwise the property itself is returned, which callers compare by identity to
 *  avoid rebuilding the step schema. */
export function memoryPropertyFor(property: any, value: any, chatInputEnabled = false): any {
	let legacy = value?.kind ? LEGACY_MEMORY_VARIANTS[value.kind] : undefined
	if (!legacy || !property?.oneOf) return property
	// The baked id field is offered only to a value saved with the key (by presence, not content,
	// or clearing it to retype would remove the field mid-edit), and never in a chat flow, which
	// runs on the conversation id and drops it on save; there the nested form removes the key on
	// open, as the hidden field did before.
	if (value.kind === 'auto' && (chatInputEnabled || !('memory_id' in value))) {
		const { memory_id: _, ...properties } = legacy.properties
		legacy = { ...legacy, properties }
	}
	return { ...property, oneOf: [...property.oneOf, legacy] }
}

function migrateAiAgentInputTransforms(
	inputTransforms: Record<string, InputTransform>
): Record<string, InputTransform> {
	// Migrate user_images → user_attachments
	if ('user_images' in inputTransforms && !('user_attachments' in inputTransforms)) {
		inputTransforms.user_attachments = inputTransforms.user_images
		delete inputTransforms.user_images
	}

	// Check if this has the legacy format
	if ('messages_context_length' in inputTransforms && !('memory' in inputTransforms)) {
		const legacyValue = inputTransforms.messages_context_length
		if (legacyValue) {
			if (legacyValue?.type === 'static') {
				inputTransforms.memory = {
					type: 'static',
					value: {
						kind: 'auto',
						context_length: legacyValue.value ?? 0
					}
				}
			} else if (legacyValue.type === 'javascript') {
				// For dynamic expressions, wrap in the new format
				inputTransforms.memory = {
					type: 'javascript',
					expr: `{ kind: 'auto', context_length: ${legacyValue.expr} }`
				}
			}

			// Remove the legacy field
			delete inputTransforms.messages_context_length
		}
	}

	return inputTransforms
}

export async function loadSchemaFromModule(
	module: FlowModule,
	// The acting workspace when the flow editor runs in an AI session; else the nav workspace.
	workspace?: string,
	/** A script step test runs take from the user's draft: its inputs are the draft's. */
	fromDraft = false
): Promise<{
	input_transforms: Record<string, InputTransform>
	schema: Schema
}> {
	const mod = module.value

	if (mod.type == 'rawscript' || mod.type === 'script' || mod.type === 'flow') {
		let schema: Schema
		let usedDraft = false
		if (mod.type === 'rawscript') {
			schema = emptySchema()
			await inferArgs(
				mod.language!,
				mod.content ?? '',
				schema,
				module.id === 'preprocessor' ? 'preprocessor' : undefined
			)
		} else if (mod.type == 'script' && mod.path && mod.path != '') {
			const draft = fromDraft
				? await ownScriptDraft(mod.path, workspace ?? get(workspaceStore)!).catch(() => undefined)
				: undefined
			if (draft) {
				usedDraft = true
				schema = isSchema(draft.schema) ? draft.schema : emptySchema()
				if (!isSchema(draft.schema)) await inferArgs(draft.language, draft.content, schema)
			} else {
				schema = await loadSchemaFromPath(mod.path!, mod.hash, workspace)
			}
		} else if (mod.type == 'flow' && mod.path && mod.path != '') {
			schema = await loadSchemaFlow(mod.path!, workspace)
		} else {
			return {
				input_transforms: {},
				schema: emptySchema()
			}
		}

		const keys = Object.keys(schema?.properties ?? {})

		let input_transforms = mod.input_transforms ?? {}

		if (JSON.stringify(keys.sort()) !== JSON.stringify(Object.keys(input_transforms).sort())) {
			input_transforms = keys.reduce((accu, key) => {
				let nv =
					input_transforms[key] ??
					(module.id == 'failure' && ['message', 'name', 'step_id'].includes(key)
						? { type: 'javascript', expr: `error.${key}` }
						: {
								type: 'static',
								value: undefined
							})
				accu[key] = nv
				return accu
			}, {})
			// A draft is undone by a discard: the inputs it drops keep their values for then.
			if (usedDraft) input_transforms = { ...(mod.input_transforms ?? {}), ...input_transforms }
		}

		return {
			input_transforms: input_transforms,
			schema: schema ?? emptySchema()
		}
	} else if (mod.type === 'aiagent') {
		let input_transforms = migrateAiAgentInputTransforms(mod.input_transforms ?? {})
		// A linked step's brain lives in the resource, so only the inputs it holds itself are kept:
		// filling the brain keys back in would re-add the very fields linking strips, and they would
		// be persisted on the next save.
		const brainKeys = Object.keys(AI_AGENT_SCHEMA.properties ?? {})
		// The inputs MCP tools take their server from are the step's too. A linked step's tools are
		// the agent's and not known here, so any key that is no agent field is taken to be one.
		const mcpInputs = mod.agent
			? Object.keys(input_transforms).filter(
					(k) => !brainKeys.includes(k) && !AGENT_LINKED_STEP_KEYS.includes(k)
				)
			: mcpPassedInputs(mod.tools)
		const keys = [...(mod.agent ? AGENT_LINKED_STEP_KEYS : brainKeys), ...mcpInputs]
		return {
			input_transforms: keys.reduce((accu, key) => {
				const transform =
					input_transforms[key] ??
					// A present history input or override is the step's choice at runtime, so it gets no
					// placeholder.
					(AGENT_UNSEEDED_KEYS.includes(key) || mcpInputs.includes(key)
						? undefined
						: { type: 'static', value: undefined })
				if (transform) accu[key] = transform
				return accu
			}, {}),
			// A copy per step, never the shared constant: the form writes back into the property it
			// renders (`InputTransformForm` binds `schema.properties[argName]`), and the tool names
			// one step offers would otherwise become every step's.
			schema: withMcpInputs(structuredClone(AI_AGENT_SCHEMA), mcpInputs)
		}
	} else if (mod.type === 'aidecision') {
		const input_transforms = mod.input_transforms ?? {}
		return {
			input_transforms: Object.keys(AI_DECISION_SCHEMA.properties ?? {}).reduce((accu, key) => {
				accu[key] = input_transforms[key] ?? { type: 'static', value: undefined }
				return accu
			}, {}),
			schema: structuredClone(AI_DECISION_SCHEMA)
		}
	}

	return {
		input_transforms: {},
		schema: emptySchema()
	}
}
