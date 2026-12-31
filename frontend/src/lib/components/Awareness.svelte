<script lang="ts">
	import { awarenessStore, userStore } from '$lib/stores'
	import { BROWSER } from 'esm-env'
	import Popover from './meltComponents/Popover.svelte'
	import { userColorClass, userInitials } from './userInitials'

	let url = BROWSER ? window.location.pathname : ''
	let users = $derived(
		Object.entries($awarenessStore ?? {})
			.filter(([a, b]) => b == url && a != $userStore?.username)
			.map(([a]) => a)
	)

	// Same cap as the draft badge: 3 circles, or 2 and a "+N" from 4 people on.
	const MAX_CIRCLES = 3
	let visibleUsers = $derived(users.length <= MAX_CIRCLES ? users : users.slice(0, MAX_CIRCLES - 1))
	let overflowCount = $derived(users.length - visibleUsers.length)
</script>

{#if users.length > 0}
	<!-- The editor sits under this header: opening on hover must not take its focus. -->
	<Popover
		openOnHover
		debounceDelay={50}
		enableFlyTransition
		disableFocusTrap
		openFocus={null}
		closeFocus={null}
		class="inline-flex items-center"
	>
		{#snippet trigger()}
			<span class="isolate flex -space-x-1">
				{#each visibleUsers as user (user)}
					<span
						class="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full ring-2 ring-surface text-2xs font-semibold text-white {userColorClass(
							user
						)}"
					>
						{userInitials(user)}
					</span>
				{/each}
				{#if overflowCount > 0}
					<span
						class="inline-flex h-6 w-6 shrink-0 items-center justify-center rounded-full ring-2 ring-surface bg-gray-500 text-2xs font-semibold text-white"
					>
						+{overflowCount}
					</span>
				{/if}
			</span>
		{/snippet}
		{#snippet content()}
			<div class="flex flex-col gap-2 min-w-[12rem] max-w-xs text-xs p-3">
				<p class="text-secondary">
					{users.length === 1 ? '1 other person' : `${users.length} other people`} on this page
				</p>
				<ul class="flex flex-col divide-y border-t max-h-72 overflow-auto">
					{#each users as user (user)}
						<li class="flex items-center gap-2 py-1.5">
							<span
								class="inline-flex h-5 w-5 shrink-0 items-center justify-center rounded-full text-[9px] font-semibold text-white {userColorClass(
									user
								)}"
							>
								{userInitials(user)}
							</span>
							<span class="truncate text-primary">{user}</span>
						</li>
					{/each}
				</ul>
			</div>
		{/snippet}
	</Popover>
{/if}
