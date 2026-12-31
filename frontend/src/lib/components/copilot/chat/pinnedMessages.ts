import { expanded, messageDraft } from './chatDraft'
import type { DisplayMessage } from './shared'

/**
 * A message the user pinned in a session. It holds its own copy of the text: compaction and
 * a restart from an earlier message both drop the transcript row, and the pin outlives them.
 */
export type PinnedMessage = {
	id: string
	role: 'user' | 'assistant'
	/** The message's `content` as stored, which is what ties the pin to its transcript row. */
	content: string
	/** What the pin reads as, when it differs from `content` (collapsed pastes expanded). */
	text?: string
	pinnedAt: number
}

export type PinnableMessage = Extract<DisplayMessage, { role: 'user' | 'assistant' }>

/** Messages carry no id, so a pin finds its row by role and content: two rows saying the
 * same thing are the same pin. */
export function pinKey(message: { role: string; content: string }): string {
	return `${message.role}\n${message.content}`
}

export function isPinnable(message: DisplayMessage): message is PinnableMessage {
	if (message.role !== 'user' && message.role !== 'assistant') return false
	if (message.role === 'assistant' && message.streaming) return false
	return message.content.trim() !== ''
}

export function pinFor(message: PinnableMessage, id: string): PinnedMessage {
	const text = message.role === 'user' ? expanded(messageDraft(message)) : message.content
	return {
		id,
		role: message.role,
		content: message.content,
		...(text !== message.content ? { text } : {}),
		pinnedAt: Date.now()
	}
}

export function pinText(pin: PinnedMessage): string {
	return pin.text ?? pin.content
}
