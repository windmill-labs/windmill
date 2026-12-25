export type AiSandbox = 'claudesandbox' | 'codexsandbox' | 'pisandbox'

export function isAiSandbox(lang: string | undefined): lang is AiSandbox {
	return lang === 'claudesandbox' || lang === 'codexsandbox' || lang === 'pisandbox'
}

/** The coding agents offered as script templates. */
export const aiSandboxes: { label: string; subkind: AiSandbox }[] = [
	{ label: 'Claude Code', subkind: 'claudesandbox' },
	{ label: 'Codex', subkind: 'codexsandbox' },
	{ label: 'Pi', subkind: 'pisandbox' }
]
