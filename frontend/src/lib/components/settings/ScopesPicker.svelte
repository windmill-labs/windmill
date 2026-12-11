<script lang="ts">
	import Toggle from '../Toggle.svelte'
	import ScopeSelector from './ScopeSelector.svelte'

	interface Props {
		workspaceId?: string
		/** Existing scopes, seeding the selection */
		initialScopes?: string[]
		/** Final scope value: null = unrestricted/full access, array = explicit list */
		value: string[] | null
		/** Read-only flag, two-way bound so the inline toggle below the
		 *  "Restrict to specific scopes" switch writes back. */
		readOnly?: boolean
		/** Offer `users:provision`, which only a superadmin, instance-wide token can use. */
		offerProvision?: boolean
	}

	let {
		workspaceId = '',
		initialScopes,
		value = $bindable(),
		readOnly = $bindable(false),
		offerProvision = false
	}: Props = $props()

	// Only meaningful when the user has turned "Limit token permissions" on.
	// Reset when they un-limit so the flag doesn't quietly stick if they
	// re-enable later.
	$effect(() => {
		if (!limited && readOnly) {
			readOnly = false
		}
	})

	let limited = $state((initialScopes ?? []).length > 0)
	let standardScopes = $state<string[]>([...(initialScopes ?? [])])

	const PROVISION_SCOPE = 'users:provision'
	// A picked provision scope stays on screen: dropping it unseen would widen the token, or
	// leave it with no scope at all, which means unrestricted.
	const hiddenScopes = $derived(
		offerProvision || standardScopes.includes(PROVISION_SCOPE) ? [] : [PROVISION_SCOPE]
	)

	$effect(() => {
		value = limited && standardScopes.length > 0 ? standardScopes : null
	})
</script>

<div class="flex flex-col gap-2">
	<Toggle
		bind:checked={limited}
		options={{
			right: 'Restrict to specific scopes',
			rightTooltip:
				'When off, the token can call any endpoint its rights allow. Turn on to allow only the scopes you pick: this narrows what the token can do, never widens it.'
		}}
		size="xs"
	/>
	{#if limited && standardScopes.length === 0}
		<p class="text-2xs text-yellow-600 dark:text-yellow-400">
			Pick at least one scope: with none picked, the token is not restricted.
		</p>
	{/if}
	{#if limited}
		<ScopeSelector
			bind:selectedScopes={standardScopes}
			workspaceId={workspaceId || undefined}
			{hiddenScopes}
		>
			{#snippet topSlot()}
				<Toggle
					bind:checked={readOnly}
					options={{
						right: 'Read-only',
						rightTooltip:
							'Restricts this token to GET/HEAD endpoints. Any mutating request (POST/PUT/PATCH/DELETE) or job-run action will be rejected with 403, regardless of the scopes selected below.'
					}}
					size="xs"
				/>
			{/snippet}
		</ScopeSelector>
	{/if}
</div>
