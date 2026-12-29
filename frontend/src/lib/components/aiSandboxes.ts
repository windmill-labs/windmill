export type AiSandbox = 'claudesandbox' | 'codexsandbox' | 'opencodesandbox' | 'pisandbox'

export function isAiSandbox(lang: string | undefined): lang is AiSandbox {
	return aiSandboxes.some((s) => s.subkind === lang)
}

/** The coding agents offered as script templates. */
export const aiSandboxes: { label: string; subkind: AiSandbox }[] = [
	{ label: 'Claude Code', subkind: 'claudesandbox' },
	{ label: 'Codex', subkind: 'codexsandbox' },
	{ label: 'OpenCode', subkind: 'opencodesandbox' },
	{ label: 'Pi', subkind: 'pisandbox' }
]
