<script lang="ts">
	import type { Snippet } from 'svelte'
	import { Button } from './common'
	import Alert from './common/alert/Alert.svelte'

	// Shown instead of content written by someone other than the viewer that would run with the
	// viewer's session: runnable-authored markup on the public app surfaces, or a whole app in an
	// editor (`AppRenderTrustGate`). Nothing in `children` mounts until the viewer approves.
	let {
		children,
		title = 'This content is not rendered',
		message,
		approveLabel = 'Enable rendering',
		onApprove
	}: {
		/** Absent when `onApprove` mounts the content elsewhere. */
		children?: Snippet
		title?: string
		message?: Snippet
		approveLabel?: string
		/** Runs before the content mounts; a throw keeps it unmounted. */
		onApprove?: () => Promise<void> | void
	} = $props()
	let approved = $state(false)
	let approving = $state(false)

	async function approve() {
		approving = true
		try {
			await onApprove?.()
			approved = true
		} catch (e) {
			console.error(e)
		} finally {
			approving = false
		}
	}
</script>

{#if approved}
	{@render children?.()}
{:else}
	<Alert type="error" {title}>
		<div class="flex flex-col items-start gap-2">
			{#if message}
				{@render message()}
			{:else}
				<p>
					Rendering it can expose you to <a
						href="https://owasp.org/www-community/attacks/xss/"
						target="_blank"
						rel="noreferrer"
						class="underline">XSS attacks</a
					>. Only enable it if you trust the author of this app.
				</p>
			{/if}
			<Button unifiedSize="sm" variant="default" loading={approving} onclick={approve}>
				{approveLabel}
			</Button>
		</div>
	</Alert>
{/if}
