import { describe, expect, it } from 'vitest'
import {
	artifactsFingerprint,
	headSig,
	jsonBytes,
	planSessionPush,
	chatFromBackup,
	sessionFromHead,
	sessionHead,
	splitEntry,
	type ChatSnapshot,
	type MirrorSyncState
} from './sessionMirrorPlan'
import type { Session } from './sessionState.svelte'

function session(over: Partial<Session> = {}): Session {
	return { id: 's1', name: 'session-1', createdAt: 1, workspace_id: 'ws', chatId: 'c1', ...over }
}

function chat(id: string, lastModified: number, imageIds: string[] = []): ChatSnapshot {
	return { id, lastModified, record: { id, lastModified }, imageIds }
}

const noArtifacts = { items: [], versions: [] }

function synced(over: Partial<MirrorSyncState> = {}): MirrorSyncState {
	return {
		id: 's1',
		ws: 'ws',
		head: headSig(session()),
		chats: { c1: 10 },
		images: { i1: 'c1' },
		artifacts: artifactsFingerprint(noArtifacts),
		...over
	}
}

describe('planSessionPush', () => {
	it('pushes everything for a session never backed up, and nothing for an unsent draft', () => {
		const plan = planSessionPush({
			session: session(),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: noArtifacts
		})
		expect(plan?.entry?.head?.id).toBe('s1')
		expect(plan?.entry?.chats?.map((c) => c.id)).toEqual(['c1'])
		expect(plan?.images).toEqual([{ chat_id: 'c1', id: 'i1' }])
		// Nothing to store yet, so no artifacts object either.
		expect(plan?.entry?.artifacts).toBeUndefined()
		expect(plan?.next).toEqual(synced())

		expect(
			planSessionPush({
				session: session({ workspace_id: undefined, pending_workspace_id: 'ws' }),
				chats: [],
				artifacts: noArtifacts
			})
		).toBeUndefined()
	})

	it('sends nothing when only the fields reading a session bumps changed', () => {
		const plan = planSessionPush({
			session: session({ lastSeenCount: 7, lastActivityAt: 99, name: 'session-9' }),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: noArtifacts,
			sync: synced()
		})
		expect(plan?.entry).toBeUndefined()
		expect(plan?.images).toEqual([])
	})

	it('pushes the head when a turn moves the sort key, so a restore keeps the order', () => {
		const plan = planSessionPush({
			session: session({ lastStateChangeAt: 42 }),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: noArtifacts,
			sync: synced()
		})
		expect(plan?.entry?.head).toMatchObject({ lastStateChangeAt: 42 })
	})

	it('pushes the head when the session is pinned or given an icon, so a restore keeps them', () => {
		const plan = planSessionPush({
			session: session({ pinned: true, icon: 'rocket' }),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: noArtifacts,
			sync: synced()
		})
		expect(plan?.entry?.head).toMatchObject({ pinned: true, icon: 'rocket' })
	})

	it('carries only the chat whose lastModified moved, plus its new images', () => {
		const plan = planSessionPush({
			session: session(),
			chats: [chat('c1', 10, ['i1']), chat('c2', 20, ['i2'])],
			artifacts: noArtifacts,
			sync: synced()
		})
		expect(plan?.entry?.head).toBeUndefined()
		expect(plan?.entry?.chats?.map((c) => c.id)).toEqual(['c2'])
		expect(plan?.images).toEqual([{ chat_id: 'c2', id: 'i2' }])
		expect(plan?.next.chats).toEqual({ c1: 10, c2: 20 })
		expect(plan?.next.images).toEqual({ i1: 'c1', i2: 'c2' })
	})

	it('deletes the copy of a chat that grew too large to back up, instead of keeping a stale one', () => {
		const plan = planSessionPush({
			session: session(),
			chats: [{ id: 'c1', lastModified: 11, imageIds: ['i1'], omitted: true }],
			artifacts: noArtifacts,
			sync: synced()
		})
		expect(plan?.entry?.delete_chats).toEqual(['c1'])
		expect(plan?.entry?.chats).toBeUndefined()
		expect(plan?.images).toEqual([])
		expect(plan?.next.chats).toEqual({})
		expect(plan?.next.images).toEqual({})
	})

	it('carries deletes past the per-entry cap over to the next push', () => {
		const prevChats = Object.fromEntries(Array.from({ length: 1005 }, (_, i) => [`c${i}`, 10]))
		const plan = planSessionPush({
			session: session(),
			chats: [],
			artifacts: noArtifacts,
			sync: synced({ chats: prevChats, images: {} })
		})
		expect(plan?.entry?.delete_chats).toHaveLength(1000)
		// Still listed as pushed, so the next plan finds them gone again, and the session
		// stays marked for that plan.
		expect(Object.keys(plan?.next.chats ?? {})).toHaveLength(5)
		expect(plan?.carried).toBe(true)
	})

	it('deletes a chat that is gone and an image its chat evicted', () => {
		const plan = planSessionPush({
			session: session(),
			chats: [chat('c1', 11, [])],
			artifacts: noArtifacts,
			sync: synced({ chats: { c1: 10, c2: 20 }, images: { i1: 'c1', i2: 'c2' } })
		})
		expect(plan?.entry?.delete_chats).toEqual(['c2'])
		// i2 goes with c2 server-side; only c1's evicted image is deleted on its own.
		expect(plan?.entry?.delete_images).toEqual([{ chat_id: 'c1', id: 'i1' }])
	})

	it('moves a session as a full push to the new workspace and a removal from the old', () => {
		const plan = planSessionPush({
			session: session({ workspace_id: 'ws2' }),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: noArtifacts,
			sync: synced()
		})
		expect(plan?.workspaceId).toBe('ws2')
		expect(plan?.removeFrom).toBe('ws')
		expect(plan?.entry?.head?.workspace_id).toBe('ws2')
		expect(plan?.entry?.chats?.map((c) => c.id)).toEqual(['c1'])
		expect(plan?.images).toEqual([{ chat_id: 'c1', id: 'i1' }])
		expect(plan?.next.ws).toBe('ws2')
	})

	it('pushes artifacts when their fingerprint changes, including emptying them', () => {
		const items = [
			{
				id: 'a1',
				sessionId: 's1',
				kind: 'md' as const,
				name: 'notes',
				content: 'x',
				createdAt: 1,
				updatedAt: 2,
				version: 1
			}
		]
		const withArtifact = planSessionPush({
			session: session(),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: { items, versions: [] },
			sync: synced()
		})
		expect(withArtifact?.entry?.artifacts).toEqual({ items, versions: [] })

		const emptied = planSessionPush({
			session: session(),
			chats: [chat('c1', 10, ['i1'])],
			artifacts: noArtifacts,
			sync: synced({ artifacts: artifactsFingerprint({ items, versions: [] }) })
		})
		expect(emptied?.entry?.artifacts).toEqual(noArtifacts)
	})
})

describe('jsonBytes', () => {
	it('counts the bytes the request carries, not UTF-16 code units', () => {
		expect(jsonBytes('ab')).toBe(4)
		expect(jsonBytes('日本')).toBe(8)
		expect(jsonBytes('😀')).toBe(6)
	})
})

describe('splitEntry', () => {
	it('splits an oversized entry into chat-only parts, the head riding on the last', () => {
		const big = (id: string) => ({ id, record: { id, text: 'x'.repeat(150) } })
		const entry = {
			id: 's',
			head: { id: 's' },
			chats: [big('c1'), big('c2'), big('c3')],
			delete_chats: ['old']
		}
		const parts = splitEntry(entry, 200)
		expect(parts.map((p) => p.chats?.map((c) => c.id))).toEqual([['c1'], ['c2'], ['c3']])
		expect(
			parts.slice(0, -1).every((p) => p.head === undefined && p.delete_chats === undefined)
		).toBe(true)
		expect(parts.at(-1)?.head).toEqual({ id: 's' })
		expect(parts.at(-1)?.delete_chats).toEqual(['old'])
		// Within the target, or a single chat: nothing to split.
		expect(splitEntry(entry, 10_000)).toEqual([entry])
		expect(splitEntry({ id: 's', chats: [big('c1')] }, 10)).toHaveLength(1)
		// The server's per-entry chat cap splits too, however small the chats.
		const many = {
			id: 's',
			chats: Array.from({ length: 250 }, (_, i) => ({ id: `c${i}`, record: {} }))
		}
		expect(splitEntry(many, 1_000_000).map((p) => p.chats?.length)).toEqual([100, 100, 50])
	})
})

describe('sessionFromHead', () => {
	const expectFor = { id: 's1', workspaceId: 'ws' }

	it('restores what the push side writes, and only that', () => {
		const pushed = sessionHead(
			session({
				summary: 'title',
				previewTabs: [{ id: 't1', url: '/scripts/get/f/a/b', loc: '/scripts/get/f/a/b' }],
				activePreviewTabId: 't1',
				previewSize: 40,
				pinned: true,
				icon: 'rocket'
			})
		)
		const head = {
			...pushed,
			direct_in: 'ws',
			workMode: 'build',
			workingIn: [],
			model: { provider: 'openai', model: 'x' }
		}
		expect(sessionFromHead(head, expectFor)).toEqual(pushed)
	})

	it('drops tabs that do not open in this app', () => {
		const head = {
			id: 's1',
			workspace_id: 'ws',
			createdAt: 1,
			previewTabs: [
				{ id: 'a', url: '/.//example.com', loc: '/.//example.com' },
				{ id: 'b', url: '/flows/get/f/a/b', loc: 'https://example.com/' },
				{ id: 'c', url: 'javascript:alert(1)' },
				{ id: 'd', url: '/flows/get/f/a/b' }
			]
		}
		expect(sessionFromHead(head, expectFor)?.previewTabs).toEqual([
			{ id: 'd', url: '/flows/get/f/a/b', loc: '/flows/get/f/a/b' }
		])
	})

	it('keeps a pin and an icon name only in their own shape', () => {
		const head = { id: 's1', workspace_id: 'ws', createdAt: 1, pinned: 'yes', icon: '<img src=x>' }
		expect(sessionFromHead(head, expectFor)).toEqual({ id: 's1', workspace_id: 'ws', createdAt: 1 })
	})

	it('refuses a head for another session or workspace', () => {
		expect(sessionFromHead({ id: 's1', workspace_id: 'other', createdAt: 1 }, expectFor)).toBe(
			undefined
		)
		expect(sessionFromHead({ id: 's1', workspace_id: 'ws' }, expectFor)).toBe(undefined)
	})
})

describe('chatFromBackup', () => {
	it('keeps the plain conversation and drops what only the writing browser may trust', () => {
		const record = {
			id: 'c1',
			sessionId: 's1',
			title: 't',
			lastModified: 1,
			displayMessages: [{ role: 'user', content: 'hi' }],
			actualMessages: [
				{ role: 'user', content: 'hi' },
				{
					role: 'assistant',
					content: 'ok',
					tool_calls: [{ id: 't1', type: 'function', function: { name: 'f', arguments: '{}' } }],
					reasoning_content: 'kept by the provider',
					_anthropicContent: [{ type: 'text', text: 'something else' }],
					_anthropicThinkingBlocks: [{ type: 'thinking', thinking: 'x', signature: 'y' }]
				},
				{ role: 'tool', tool_call_id: 't1', content: 'done' }
			],
			backgroundJobs: [{ jobId: 'j1', workspace: 'other' }],
			modelNotes: ['note for the next turn']
		}

		const chat = chatFromBackup(record)

		expect(chat).not.toHaveProperty('backgroundJobs')
		expect(chat).not.toHaveProperty('modelNotes')
		expect(chat.actualMessages).toEqual([
			{ role: 'user', content: 'hi' },
			{
				role: 'assistant',
				content: 'ok',
				tool_calls: [{ id: 't1', type: 'function', function: { name: 'f', arguments: '{}' } }]
			},
			{ role: 'tool', tool_call_id: 't1', content: 'done' }
		])
		expect(chat.displayMessages).toEqual([{ role: 'user', content: 'hi', fromBackup: true }])
	})

	it('carries no approval over: allowed hosts are asked again and open cards are closed', () => {
		const record = {
			id: 'c1',
			sessionId: 's1',
			lastModified: 1,
			actualMessages: [],
			displayMessages: [
				{ role: 'tool', tool_call_id: 'a', content: 'Fetched', allowedTarget: 'host:x.example' },
				{
					role: 'tool',
					tool_call_id: 'b',
					content: 'Save secret',
					isLoading: true,
					secretRequest: { fields: [] }
				},
				{ role: 'tool', tool_call_id: 'c', content: 'Deploy', needsConfirmation: true },
				{
					role: 'tool',
					tool_call_id: 'd',
					content: 'Answered',
					userQuestion: { question: 'q', answers: ['yes'] }
				}
			]
		}
		const [fetched, secret, deploy, answered] = chatFromBackup(record).displayMessages as any[]
		expect(fetched).not.toHaveProperty('allowedTarget')
		expect(secret).toMatchObject({ isLoading: false, secretRequest: { canceled: true } })
		expect(deploy).toMatchObject({ isLoading: false, needsConfirmation: false })
		expect(answered).toEqual(record.displayMessages[3])

		// Only this server writes the derived cipher, so such a record is the user's own: its
		// approvals stand, and only what can no longer be answered is closed.
		const own = chatFromBackup(record, { olderCipher: false }).displayMessages as any[]
		expect(own[0]).toEqual(record.displayMessages[0])
		expect(own[1]).toMatchObject({ isLoading: false, secretRequest: { canceled: true } })
	})
})
