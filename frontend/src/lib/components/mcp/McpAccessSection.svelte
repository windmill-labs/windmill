<script lang="ts">
	import type { Snippet } from 'svelte'
	import { Button } from '$lib/components/common'
	import { Wrench } from 'lucide-svelte'
	import McpToolsModal from './McpToolsModal.svelte'
	import type { ToolsetLevel } from './toolsets.svelte'

	interface Props {
		title?: string
		/** The tools "Show tools" lists: a level's, or the scripts and flows a role offers as tools
		 *  in `workspace`. None hides the button. */
		tools?: { level?: ToolsetLevel; workspace?: string }
		children: Snippet
	}

	let { title = 'Access', tools, children }: Props = $props()

	let open = $state(false)
	const shown = $derived(!!tools && (!!tools.level || !!tools.workspace))
</script>

<div class="flex flex-col gap-1">
	<div class="flex items-center gap-1.5">
		<span class="text-xs font-semibold text-emphasis">{title}</span>
		{#if shown}
			<div class="grow"></div>
			<Button
				variant="subtle"
				unifiedSize="2xs"
				startIcon={{ icon: Wrench }}
				onClick={() => (open = true)}
			>
				Show tools
			</Button>
		{/if}
	</div>
	{@render children()}
</div>
{#if shown}
	<McpToolsModal bind:open level={tools?.level} workspace={tools?.workspace} />
{/if}
