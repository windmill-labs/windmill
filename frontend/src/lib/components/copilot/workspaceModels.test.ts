import { describe, expect, it, vi } from 'vitest'
import type { CopilotInfo } from '$lib/aiStore'
import { newAgentProvider, workspaceModels } from './workspaceModels'

const storage = vi.hoisted(() => ({ stored: undefined as unknown }))
vi.mock('../aiProviderStorage', () => ({ loadStoredConfig: () => storage.stored }))

const INFO: CopilotInfo = {
	enabled: true,
	workspaceDisabled: false,
	aiModels: [
		{ provider: 'anthropic', model: 'claude-sonnet-5' },
		{ provider: 'googleai', model: 'gemini-3-pro' },
		{ provider: 'openai', model: 'gpt-6' },
		{ provider: 'openai', model: 'gpt-6-luna' }
	],
	defaultModel: { provider: 'googleai', model: 'gemini-3-pro' },
	// A decision answers typed values, so an output limit does not keep it off this model.
	maxTokensPerModel: { 'openai:gpt-6-luna': 1000 }
}

describe('workspace models', () => {
	it('marks what an agent or a decision cannot run on', () => {
		expect(workspaceModels(INFO).map((m) => [m.model, m.unavailable])).toEqual([
			['claude-sonnet-5', undefined],
			['gemini-3-pro', 'Needs an AI resource'],
			['gpt-6', undefined],
			['gpt-6-luna', undefined]
		])
		expect(workspaceModels(INFO, true).map((m) => [m.model, m.unavailable])).toEqual([
			['gpt-6-luna', undefined]
		])
		expect(workspaceModels({ ...INFO, freeTier: { exhausted: false } as never })).toEqual([])
	})

	it('starts a new agent on a usable model, past a stale personal default', () => {
		storage.stored = { kind: 'openai', resource: '$ai_settings', model: 'gpt-gone' }
		// The default is Gemini, which this path refuses, so the first usable model wins.
		expect(newAgentProvider(INFO)).toEqual({
			kind: 'anthropic',
			model: 'claude-sonnet-5',
			resource: '$ai_settings'
		})
		// AI settings that could not be read are no reason to drop it.
		expect(newAgentProvider(undefined)).toEqual(storage.stored)
	})
})
