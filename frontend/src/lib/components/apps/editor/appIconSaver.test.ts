import { afterEach, beforeEach, describe, expect, it, vi } from 'vitest'
import { createAppIconSaver, type IconTarget } from './appIconSaver'
import type { AppIcon } from '$lib/components/apps/appIcon'

const red: AppIcon = { kind: 'lucide', name: 'rocket', color: '#ff0000' }
const blue: AppIcon = { kind: 'lucide', name: 'rocket', color: '#0000ff' }
const appA: IconTarget = { workspace: 'w', path: 'u/a/one' }
const appB: IconTarget = { workspace: 'w', path: 'u/a/two' }

describe('createAppIconSaver', () => {
	beforeEach(() => vi.useFakeTimers())
	afterEach(() => vi.useRealTimers())

	it('sends edits in order, each to the app it was made on', async () => {
		const sent: string[] = []
		let releaseFirst!: () => void
		const save = vi.fn(async (target: IconTarget, icon: AppIcon | undefined) => {
			if (sent.length === 0) await new Promise<void>((r) => (releaseFirst = r))
			sent.push(`${target.path}:${icon?.kind === 'lucide' ? icon.color : 'none'}`)
		})
		const saver = createAppIconSaver(save, () => {})

		saver.edit(red, appA)
		saver.edit(blue, appA)
		await vi.advanceTimersByTimeAsync(500)
		// The page moved to another app while the first save is still in flight.
		saver.edit(undefined, appB)
		const done = saver.flush()
		releaseFirst()
		await done

		expect(sent).toEqual(['u/a/one:#0000ff', 'u/a/two:none'])
	})

	it('keeps saving after a failed save', async () => {
		const onError = vi.fn()
		const save = vi.fn().mockRejectedValueOnce(new Error('boom')).mockResolvedValue(undefined)
		const saver = createAppIconSaver(save, onError)

		saver.edit(red, appA)
		await saver.flush()
		saver.edit(blue, appA)
		await saver.flush()

		expect(onError).toHaveBeenCalledOnce()
		expect(save).toHaveBeenLastCalledWith(appA, blue)
	})
})
