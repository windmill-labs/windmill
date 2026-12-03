import { initWasmTs } from '$lib/infer'
import { sendUserToast } from '$lib/toast'
import {
	approximateFindPythonRelativePath,
	isTypescriptRelativePath,
	parseTypescriptDeps
} from '$lib/relative_imports'

/** Whether `code` imports other workspace scripts, relatively or by path. */
export async function importsWorkspaceScripts(
	language: string | undefined,
	code: string | undefined
): Promise<boolean> {
	if (!code) return false
	if (language === 'python3') return approximateFindPythonRelativePath(code).length > 0
	if (['bun', 'bunnative', 'deno', 'nativets'].includes(language ?? '')) {
		await initWasmTs()
		return parseTypescriptDeps(code).some(isTypescriptRelativePath)
	}
	return false
}

/** Whether a flow's steps use workspace scripts, by path or through an inline step's imports. */
export async function flowUsesWorkspaceScripts(value: unknown): Promise<boolean> {
	const inline: Promise<boolean>[] = []
	const byPath = (v: unknown): boolean => {
		if (Array.isArray(v)) return v.some(byPath)
		if (!v || typeof v !== 'object') return false
		const o = v as Record<string, unknown>
		if (o.type === 'script' && typeof o.path === 'string' && !o.path.startsWith('hub/')) return true
		if (o.type === 'rawscript')
			inline.push(importsWorkspaceScripts(o.language as string, o.content as string))
		return Object.values(o).some(byPath)
	}
	return byPath(value) || (await Promise.all(inline)).some(Boolean)
}

/** Why a dedicated script or flow that uses workspace scripts should keep them admin-only. */
export function dedicatedImportsNotice(kind: 'flow' | 'script') {
	return (
		(kind === 'flow'
			? 'Its steps use workspace scripts, which run in its dedicated processes.'
			: 'It imports workspace scripts, which run in its dedicated process.') +
		' Code outside of main runs there with workspace admin rights, so keep these scripts where only workspace admins can edit them.'
	)
}

/** Shown once after a deploy, when the deployed script or flow is dedicated and uses workspace scripts. */
export function warnAfterDedicatedDeploy(
	kind: 'flow' | 'script',
	path: string,
	uses: Promise<boolean>
) {
	const what = kind === 'flow' ? 'uses workspace scripts in its steps' : 'imports workspace scripts'
	void uses
		.catch(() => false)
		.then((uses) => {
			if (uses) {
				const msg = `${path} runs on dedicated workers and ${what}: keep them where only workspace admins can edit them.`
				sendUserToast(msg, 'warning', [], undefined, 15000)
			}
		})
}
