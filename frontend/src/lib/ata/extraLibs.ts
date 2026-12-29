import { typescriptDefaults } from '@codingame/monaco-vscode-standalone-typescript-language-features'

const holders = new Map<string, { count: number; lib: { dispose(): void } }>()

// Monaco returns a no-op disposable for a duplicate and invalidates the old
// disposable on replacement. Keep the current one until the last editor closes.
export function extraLibSession() {
	const paths = new Set<string>()
	const controller = new AbortController()
	return {
		signal: controller.signal,
		add(content: string, path: string) {
			const held = holders.get(path)
			if (!held) {
				holders.set(path, { count: 1, lib: typescriptDefaults.addExtraLib(content, path) })
			} else {
				if (!paths.has(path)) held.count++
				if (typescriptDefaults.getExtraLibs()[path]?.content !== content) {
					held.lib = typescriptDefaults.addExtraLib(content, path)
				}
			}
			paths.add(path)
		},
		release() {
			controller.abort()
			for (const path of paths) {
				const held = holders.get(path)!
				if (--held.count === 0) {
					held.lib.dispose()
					holders.delete(path)
				}
			}
			paths.clear()
		}
	}
}
