import { describe, expect, it } from 'vitest'
import { readdirSync, readFileSync, statSync } from 'node:fs'
import { join, relative } from 'node:path'

// A paused editor (appRunHold.ts) runs nothing of the app because every way in is held: app
// code is compiled only in eval.ts, and components and background runnables mount only where
// the hold is checked. A new way in must check it too, then be listed here.
const root = join(__dirname)

function files(dir: string): string[] {
	return readdirSync(dir).flatMap((name) => {
		const path = join(dir, name)
		if (statSync(path).isDirectory()) return files(path)
		return /\.(ts|svelte)$/.test(name) && !/\.test\.ts$/.test(name) ? [path] : []
	})
}

function sitesOf(pattern: RegExp): string[] {
	return files(root)
		.filter((path) => pattern.test(readFileSync(path, 'utf8')))
		.map((path) => relative(root, path))
		.sort()
}

describe('paused editor', () => {
	it('compiles app code only in eval.ts', () => {
		expect(sitesOf(/\bFunction\s*\(/)).toEqual(['components/helpers/eval.ts'])
	})

	it('mounts components and background runnables only where the hold is checked', () => {
		expect(sitesOf(/<ComponentInner\b/)).toEqual([
			'editor/component/Component.svelte',
			'editor/component/ComponentRendered.svelte'
		])
		expect(sitesOf(/<HiddenComponent\b/)).toEqual([
			'editor/AppPreview.svelte',
			'editor/GridEditor.svelte'
		])
	})
})
