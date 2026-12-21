import type { Item } from '$lib/utils'
import { ArrowUpCircle, Lock, RefreshCw, Unlock } from 'lucide-svelte'

/** Menu entries that lock a reference to a workspace script to one version, or release it. */
export function scriptHashItems(opts: {
	pinnedHash: string | undefined
	latestHash: string | undefined
	onSetHash: (hash: string | undefined) => void
	onReload: () => void
}): Item[] {
	const { pinnedHash, latestHash, onSetHash, onReload } = opts
	const items: Item[] = []
	if (pinnedHash) {
		if (latestHash && latestHash !== pinnedHash) {
			items.push({
				displayName: 'Update to latest hash',
				icon: ArrowUpCircle,
				action: () => {
					onSetHash(latestHash)
					onReload()
				}
			})
		}
		items.push({
			displayName: 'Unlock hash',
			icon: Unlock,
			tooltip: 'Always use the latest deployed version at that path',
			action: () => onSetHash(undefined)
		})
	} else if (latestHash) {
		items.push(
			{
				displayName: 'Lock hash',
				icon: Lock,
				tooltip: 'Always use this specific version',
				action: () => onSetHash(latestHash)
			},
			{ displayName: 'Reload latest hash', icon: RefreshCw, action: onReload }
		)
	}
	return items
}
