<script lang="ts">
	import type { Snippet } from 'svelte'

	// What a session holds, in one card beside its chat: pinned messages, edits, artifacts,
	// jobs and the context the assistant works with. SessionPanelButton opens and closes it.
	let {
		open,
		floating,
		toggle,
		onToggle,
		children
	}: {
		open: boolean
		/** Drawn over the transcript, as a popover of its button, rather than beside it. */
		floating: boolean
		/** The element holding the panel's button. */
		toggle: HTMLElement | undefined
		onToggle: () => void
		children: Snippet
	} = $props()

	let aside = $state<HTMLElement | undefined>(undefined)

	/** Moves the focus into the popover. Its rows do not follow its button in the page, so the
	 * keyboard would otherwise cross the whole transcript to reach them. */
	export function focus() {
		aside?.focus()
	}

	// A press anywhere else, or Escape, puts the popover away. Its own button is left to
	// toggle it, and Escape gives the focus back to that button.
	function dismissable(aside: HTMLElement) {
		function onPointerDown(e: PointerEvent) {
			const target = e.target as Node | null
			if (!target || aside.contains(target) || toggle?.contains(target)) return
			onToggle()
		}
		function onKeyDown(e: KeyboardEvent) {
			const focused = document.activeElement
			if (e.key !== 'Escape' || !(aside.contains(focused) || toggle?.contains(focused))) return
			onToggle()
			toggle?.querySelector('button')?.focus()
		}
		window.addEventListener('pointerdown', onPointerDown, true)
		window.addEventListener('keydown', onKeyDown)
		return () => {
			window.removeEventListener('pointerdown', onPointerDown, true)
			window.removeEventListener('keydown', onKeyDown)
		}
	}
</script>

<!-- Closed, the sections stay mounted: the jobs list announces finished jobs and asks for
     approvals from there. `relative` keeps the rows' absolute children inside this scroll
     box; without it they make the session pane scrollable and the panel scrolls away. -->
<aside
	bind:this={aside}
	aria-label="This session"
	tabindex="-1"
	{@attach floating && open ? dismissable : undefined}
	class="relative min-h-0 w-[18.5rem] flex-col gap-5 overflow-y-auto rounded-lg border border-light bg-surface-tertiary p-4 scrollbar-subtle focus:outline-none {open
		? 'flex'
		: 'hidden'} {floating ? 'shadow-lg' : ''}"
>
	{@render children()}
</aside>
