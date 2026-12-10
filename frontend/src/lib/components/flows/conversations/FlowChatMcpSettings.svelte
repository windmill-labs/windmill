<script lang="ts">
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import { ResourceService } from '$lib/gen'
	import { userStore } from '$lib/stores'
	import { base } from '$app/paths'
	import type { Item } from '$lib/utils'
	import { Plug, Plus, Check } from 'lucide-svelte'
	import { resource } from 'runed'
	import { twMerge } from 'tailwind-merge'
	import { preferredMcpResource } from '../mcpPassedInputs'

	interface Props {
		/** The flow inputs a person passes their own MCP server in. */
		inputs: string[]
		values: Record<string, any>
		setValue: (name: string, value: any) => void
		workspace?: string
	}

	let { inputs, values, setValue, workspace }: Props = $props()

	const servers = resource(
		() => workspace,
		async (workspace) =>
			workspace
				? (await ResourceService.listResource({ workspace, resourceType: 'mcp', perPage: 1000 }))
						.map((r) => r.path)
						.sort()
				: []
	)

	function pathOf(value: unknown): string | undefined {
		return typeof value === 'string' && value ? value.replace(/^\$res:/, '') : undefined
	}

	// The reader's own server is picked for them, and shown on the chip.
	$effect(() => {
		const paths = servers.current
		if (!paths) return
		for (const name of inputs) {
			const preferred = preferredMcpResource(paths, $userStore?.username, name)
			if (preferred && !pathOf(values[name])) setValue(name, `$res:${preferred}`)
		}
	})

	// Re-listed on each open: a server connected from the link below is in another tab.
	async function items(name: string): Promise<Item[]> {
		await servers.refetch()
		const current = pathOf(values[name])
		return [
			...(servers.current ?? []).map((path) => ({
				displayName: path,
				icon: path === current ? Check : undefined,
				action: () => setValue(name, `$res:${path}`)
			})),
			{
				displayName: 'Connect an MCP server',
				icon: Plus,
				href: `${base}/resources?connect_mcp=true${workspace ? `&workspace=${encodeURIComponent(workspace)}` : ''}`,
				hrefTarget: '_blank' as const
			}
		]
	}
</script>

{#each inputs as name (name)}
	{@const path = pathOf(values[name])}
	<DropdownV2 items={() => items(name)} placement="top-start" triggerLabel="MCP server for {name}">
		{#snippet buttonReplacement()}
			<span
				class={twMerge(
					'flex items-center gap-1 h-5 px-1.5 rounded text-2xs',
					path
						? 'text-secondary hover:bg-surface-hover'
						: 'text-yellow-700 dark:text-yellow-400 bg-yellow-50 dark:bg-yellow-900/30'
				)}
			>
				<Plug size={12} />
				{#if inputs.length > 1}<span class="text-tertiary">{name}:</span>{/if}
				<span class="truncate max-w-48">{path ?? 'Pick your MCP server'}</span>
			</span>
		{/snippet}
	</DropdownV2>
{/each}
