<script lang="ts" module>
	import type { Item } from '$lib/utils'

	export type DeployDropdownItem =
		| {
				label: string
				/** Gets the message typed in the hover popover, for items that deploy. */
				onClick: (deploymentMsg: string) => void
		  }
		| {
				label: string
				/** Renders a link, for an item that only navigates. */
				href: string
				hrefTarget?: Item['hrefTarget']
		  }
</script>

<script lang="ts">
	import { Button } from '$lib/components/common'
	import { Save, CornerDownLeft, GitCommitHorizontal } from 'lucide-svelte'
	import { createEventDispatcher } from 'svelte'
	import { useOperatingWorkspace } from '$lib/components/operatingWorkspace.svelte'
	import { gitModelState, noteGitModelDeploy } from '$lib/components/gitModel/gitModel.svelte'

	type DropdownItem = DeployDropdownItem

	const {
		loading = false,
		loadingSave = false,
		dropdownItems = [],
		unifiedSize = 'md',
		iconOnly = false
	}: {
		loading?: boolean
		loadingSave?: boolean
		dropdownItems?: DropdownItem[] | (() => DropdownItem[]) | undefined
		unifiedSize?: 'sm' | 'md' | 'lg'
		iconOnly?: boolean
	} = $props()

	const dispatch = createEventDispatcher()

	// In a Git model fork a deploy is a commit whose message Windmill writes from what changed,
	// so the message field would be ignored: the popover says where the deploy goes instead.
	const operatingWorkspace = useOperatingWorkspace()
	const fork = $derived(gitModelState($operatingWorkspace)?.fork ?? undefined)
	const label = $derived(fork ? 'Deploy to fork' : 'Deploy')

	let msgInput: HTMLInputElement | undefined = $state(undefined)
	let hideDropdown = $state(false)
	let deploymentMsg = $state('')
	let dropdownOpen = $state(false)

	/** Call after a successful deploy: the next deploy from the same editor would store it again,
	 *  and in a fork the bar waits for the deploy's push. */
	export function clearMessage() {
		deploymentMsg = ''
		if (fork && $operatingWorkspace) noteGitModelDeploy($operatingWorkspace)
	}

	function withMessage(items: DropdownItem[]) {
		return items.map((item) =>
			'href' in item ? item : { ...item, onClick: () => item.onClick(deploymentMsg) }
		)
	}
	let items = $derived(
		typeof dropdownItems === 'function'
			? () => withMessage(dropdownItems())
			: dropdownItems && withMessage(dropdownItems)
	)
</script>

<Button
	disabled={loading}
	loading={loadingSave}
	variant="accent"
	{unifiedSize}
	{iconOnly}
	title={iconOnly ? label : undefined}
	startIcon={{ icon: Save }}
	on:click={() => dispatch('save', deploymentMsg)}
	dropdownItems={items}
	tooltipPopover={{
		placement: 'bottom-end',
		openDelay: dropdownOpen ? 200 : 0,
		closeDelay: 0,
		portal: 'body'
	}}
	on:tooltipOpen={async ({ detail }) => {
		if (detail) {
			// Use setTimeout to ensure DOM is updated
			setTimeout(() => {
				msgInput?.focus()
			}, 0)
			hideDropdown = true
		} else {
			hideDropdown = false
		}
	}}
	{hideDropdown}
	on:dropdownOpen={({ detail }) => {
		dropdownOpen = detail
	}}
>
	{label}
	{#snippet tooltip()}
		{#if fork}
			<div
				class="flex flex-col gap-1 w-80 p-4 bg-surface rounded-lg shadow-lg dark:border z-[5001] text-xs"
				data-testid="deploy-to-fork-popover"
			>
				<span class="font-semibold text-emphasis">Deploys this version in your fork</span>
				<span class="text-secondary"
					>You and your reviewer can run it here. Live keeps running its version until your review
					is merged.</span
				>
				<span class="flex items-center gap-1 pt-1 font-mono text-2xs text-hint min-w-0">
					<GitCommitHorizontal size={12} class="shrink-0" />
					<span class="truncate">Commits to {fork.branch}</span>
				</span>
			</div>
		{:else}
			{@render messageForm()}
		{/if}
	{/snippet}
</Button>

{#snippet messageForm()}
	<div class="flex flex-row gap-2 w-80 p-4 bg-surface rounded-lg shadow-lg dark:border z-[5001]">
		<input
			type="text"
			placeholder="Deployment message"
			bind:value={deploymentMsg}
			onkeydown={async (e) => {
				if (e.key === 'Enter') {
					dispatch('save', deploymentMsg)
				}
			}}
			bind:this={msgInput}
		/>
		<Button
			unifiedSize="md"
			variant="accent"
			on:click={async () => dispatch('save', deploymentMsg)}
			endIcon={{ icon: CornerDownLeft }}
			loading={loadingSave}
		>
			Deploy
		</Button>
	</div>
{/snippet}
