import { isCloudHosted } from '$lib/cloud'

export type AiSandbox = 'claudesandbox' | 'codexsandbox' | 'pisandbox'

export function isAiSandbox(lang: string | undefined): lang is AiSandbox {
	return lang === 'claudesandbox' || lang === 'codexsandbox' || lang === 'pisandbox'
}

/** The coding agents offered as script templates. */
export const aiSandboxes: { label: string; subkind: AiSandbox }[] = [
	{ label: 'Claude Code', subkind: 'claudesandbox' },
	// Its package is over 400 MB. Workers that isolate all jobs download it on every run, and the
	// others keep each version in a cache nothing evicts: too costly for shared workers.
	...(isCloudHosted() ? [] : [{ label: 'Codex', subkind: 'codexsandbox' as const }]),
	{ label: 'Pi', subkind: 'pisandbox' }
]
