/**
 * Multi-selection over the rows of a list: ticking, shift-click ranges, and the selection mode
 * that lasts as long as anything is ticked. Each rendered row registers its item, and reads back
 * its {@link RowSelection} through {@link MultiSelection.rowSelection}.
 */
import { SvelteMap } from 'svelte/reactivity'
import type { RowSelection } from './rowSelection'

export class MultiSelection<T extends { key: string }> {
	/** The list offers multi-selection at all. */
	available = $state(true)
	private selected = new SvelteMap<string, T>()
	/** Every rendered selectable row, so a shift-click range can resolve the keys
	 * between the anchor and the clicked row back to items. */
	private registry = new SvelteMap<string, T>()
	private anchor: string | undefined = undefined

	/** @param root Where a range reads the rendered rows from; the whole page by default. */
	constructor(private root: () => ParentNode | undefined = () => document) {}

	/** Selection mode lasts exactly as long as something is selected: unticking
	 * the last row drops back to the normal list. */
	get active(): boolean {
		return this.available && this.selected.size > 0
	}

	get items(): T[] {
		return [...this.selected.values()]
	}

	has(key: string): boolean {
		return this.selected.has(key)
	}

	/** Keys of the rows currently on screen. */
	get renderedKeys(): Set<string> {
		return new Set(this.registry.keys())
	}

	/** What the row of `key` renders and calls to toggle itself. */
	rowSelection(key: string): RowSelection {
		return {
			key,
			selected: this.has(key),
			active: this.active,
			onToggle: (e) => this.toggle(key, 'shiftKey' in e && e.shiftKey)
		}
	}

	/**
	 * Drop selections whose row was on screen before a reload and is gone after it —
	 * deleted, or moved to a new path and so a new key. A row that was never on
	 * screen is left alone: a selection deliberately survives narrowing the view, so
	 * absence there is not evidence the item is gone.
	 */
	dropVanished(renderedBefore: Set<string>): void {
		for (const key of [...this.selected.keys()]) {
			if (renderedBefore.has(key) && !this.registry.has(key)) this.selected.delete(key)
		}
		if (this.selected.size === 0) this.anchor = undefined
	}

	register(item: T): void {
		this.registry.set(item.key, item)
		// Refresh the snapshot of an already-selected row too: the list may reload while a
		// selection is on, and an action must not act on a stale copy of the row.
		if (this.selected.has(item.key)) this.selected.set(item.key, item)
	}

	unregister(key: string): void {
		this.registry.delete(key)
	}

	exit(): void {
		this.selected.clear()
		this.anchor = undefined
	}

	/** Ticks every rendered row. */
	selectRendered(): void {
		for (const [key, item] of this.registry) this.selected.set(key, item)
	}

	/** Keep only these keys selected (a bulk run leaves its failures ticked so
	 * they can be retried); an empty result leaves selection mode entirely. */
	keepOnly(keys: string[]): void {
		const keep = new Set(keys)
		for (const key of [...this.selected.keys()]) {
			if (!keep.has(key)) this.selected.delete(key)
		}
		if (this.selected.size === 0) this.exit()
		else this.anchor = undefined
	}

	/** Ticks a rendered row by key. The entry stored is the one the row registered, so a click
	 * and a keyboard tick can never record different facts for the same row. */
	toggle(key: string, range = false): void {
		if (range && this.anchor != undefined && this.anchor !== key) {
			if (this.selectRange(this.anchor, key)) return
		}
		if (this.selected.has(key)) this.selected.delete(key)
		else {
			const item = this.registry.get(key)
			if (!item) return
			this.selected.set(key, item)
		}
		// Unticking the last row ends selection mode, so the row it was on is not an
		// anchor any more: the next shift-click would otherwise reach back and select
		// everything between it and the row the user just started from.
		this.anchor = this.selected.size === 0 ? undefined : key
	}

	/** Visual order is read back from the DOM: a tree nests rows and pages them
	 * in lazily, so no single array holds the rendered order of every view.
	 * Returns false when either end is off-screen, so the caller falls back to a
	 * plain toggle rather than selecting an arbitrary span. */
	private selectRange(from: string, to: string): boolean {
		const keys = Array.from(
			this.root()?.querySelectorAll<HTMLElement>('[data-row-selection-key]') ?? []
		).map((el) => el.dataset.rowSelectionKey ?? '')
		const a = keys.indexOf(from)
		const b = keys.indexOf(to)
		if (a < 0 || b < 0) return false
		for (const key of keys.slice(Math.min(a, b), Math.max(a, b) + 1)) {
			const it = this.registry.get(key)
			if (it) this.selected.set(key, it)
		}
		this.anchor = to
		return true
	}
}
