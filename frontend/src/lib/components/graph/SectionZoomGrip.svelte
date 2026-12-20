<script lang="ts">
	import { ZoomIn, ZoomOut } from 'lucide-svelte'
	import { Button } from '$lib/components/common'

	let {
		label,
		active = false,
		restore = false,
		outline = true,
		gripTop = 0,
		onZoom
	}: {
		label: string
		active?: boolean
		restore?: boolean
		/** False where the host draws the section's outline itself, behind its nodes. */
		outline?: boolean
		/** Distance from the top of the frame to the corner the grip sits on, in pixels. */
		gripTop?: number
		onZoom: () => void
	} = $props()

	const action = $derived(restore ? 'Return to previous view' : `Zoom to ${label}`)
</script>

<div
	data-zoom-frame
	class={[
		'frame pointer-events-none absolute inset-0 z-10',
		outline && 'rounded-xl outline outline-1 outline-border-selected'
	]}
	class:active
	class:restore
>
	<div
		class="grip absolute right-0 top-0 -translate-y-1/2 translate-x-1/2 rounded-md bg-surface-tertiary"
		style:top={gripTop ? `${gripTop}px` : undefined}
	>
		<Button
			unifiedSize="sm"
			variant="default"
			iconOnly
			btnClasses="border-border-selected"
			title={action}
			aria-label={action}
			aria-keyshortcuts={restore ? 'Escape' : undefined}
			startIcon={{ icon: restore ? ZoomOut : ZoomIn }}
			onClick={onZoom}
		/>
	</div>
</div>

<style>
	.frame {
		opacity: 0;
	}

	:global([data-outline-section]) > .frame {
		inset: -5px;
	}

	.frame.restore {
		box-shadow: 0 0 0 100vmax rgb(var(--color-surface-secondary) / 40%);
	}

	:global([data-outline-section]) > .frame .grip {
		position: sticky;
		top: 20px;
		width: fit-content;
		margin-left: auto;
		margin-right: 6px;
	}

	.frame.active,
	.frame:has(:global(:focus-visible)),
	:global([data-outline-section]:hover:not(:has([data-outline-section]:hover))) > .frame {
		opacity: 1;
		.grip {
			pointer-events: auto;
		}
	}
</style>
