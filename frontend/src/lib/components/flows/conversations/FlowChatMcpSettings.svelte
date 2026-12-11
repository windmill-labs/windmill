<script lang="ts">
	import DropdownV2 from '$lib/components/DropdownV2.svelte'
	import { Button } from '$lib/components/common'
	import { listVisibleMcpServers } from '$lib/components/mcp/ownServers'
	import { userStore } from '$lib/stores'
	import { base } from '$app/paths'
	import type { Item } from '$lib/utils'
	import { Plug, Plus, Check, ChevronDown } from 'lucide-svelte'
	import { resource } from 'runed'
	import { preferredMcpResource } from '../mcpPassedInputs'

	interface Props {
		/** The flow inputs a person passes their own MCP server in. */
		inputs: string[]
		/** What to call each input's server, such as the tool's name. */
		labels: Record<string, string>
		values: Record<string, any>
		setValue: (name: string, value: any) => void
		workspace?: string
	}

	let { inputs, labels, values, setValue, workspace }: Props = $props()

	const servers = resource(
		() => workspace,
		async (workspace) =>
			workspace ? (await listVisibleMcpServers(workspace)).map((r) => r.path).sort() : []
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
				displayName: 'Manage connections',
				separatorTop: true,
				icon: Plus,
				href: `${base}/resources?connect_mcp=true${workspace ? `&workspace=${encodeURIComponent(workspace)}` : ''}`,
				hrefTarget: '_blank' as const
			}
		]
	}
</script>

{#each inputs as name (name)}
	{@const path = pathOf(values[name])}
	<DropdownV2
		items={() => items(name)}
		placement="top-start"
		fixedHeight={false}
		triggerLabel="{labels[name]} MCP server"
		class="min-w-0 max-w-full"
	>
		{#snippet buttonReplacement()}
			<Button
				nonCaptureEvent
				unifiedSize="2xs"
				variant="subtle"
				title={path
					? `This chat reaches ${labels[name]} as ${path}`
					: `Pick the ${labels[name]} MCP server this chat uses`}
				wrapperClasses="min-w-0 shrink"
				btnClasses={path
					? 'min-w-0 font-normal text-secondary'
					: 'min-w-0 bg-yellow-50 dark:bg-yellow-900/30 text-yellow-800 dark:text-yellow-300'}
				startIcon={{ icon: Plug }}
				endIcon={{ icon: ChevronDown }}
			>
				<span class="truncate max-w-56">{labels[name]}: {path ?? 'pick your server'}</span>
			</Button>
		{/snippet}
	</DropdownV2>
{/each}
