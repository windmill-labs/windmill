<script lang="ts">
	import type { Snippet } from 'svelte'
	import CollapseLink from '$lib/components/CollapseLink.svelte'
	import Toggle from '$lib/components/Toggle.svelte'

	interface Props {
		admin: boolean
		superAdmin: boolean
		/** Whether the user has these rights to give. */
		canAdmin: boolean
		canSuperAdmin: boolean
		disabled?: boolean
		onAdmin: (on: boolean) => void
		onSuperAdmin: (on: boolean) => void
		/** Under the switches. */
		children?: Snippet
	}

	let {
		admin,
		superAdmin,
		canAdmin,
		canSuperAdmin,
		disabled = false,
		onAdmin,
		onSuperAdmin,
		children
	}: Props = $props()
</script>

<CollapseLink text={`Admin rights: ${superAdmin ? 'superadmin' : admin ? 'on' : 'off'}`}>
	<div class="flex flex-col gap-1">
		{#if superAdmin}
			<Toggle
				checked
				disabled
				options={{
					right: 'Workspace admin rights',
					rightTooltip:
						'Included in superadmin rights: the token is admin in every workspace it reaches.'
				}}
				size="xs"
			/>
		{:else if canAdmin}
			<Toggle
				bind:checked={() => admin, onAdmin}
				{disabled}
				options={{
					right: 'Workspace admin rights',
					rightTooltip:
						'The client gets your admin rights in the workspaces where you are admin. Off, it acts as a regular member there.'
				}}
				size="xs"
			/>
		{/if}
		{#if canSuperAdmin}
			<Toggle
				bind:checked={() => superAdmin, onSuperAdmin}
				{disabled}
				options={{
					right: 'Superadmin rights',
					rightTooltip:
						'The token carries your superadmin rights: admin in every workspace of the instance, including ones you are not a member of.'
				}}
				size="xs"
			/>
		{/if}
		{@render children?.()}
	</div>
</CollapseLink>
